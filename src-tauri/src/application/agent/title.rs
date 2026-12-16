//! 会话标题总结：首轮完成后复用会话模型生成标题，失败静默降级。
//!
//! 输入只取首轮用户与助手正文（不含思考与工具结果），裁剪后再发给模型；
//! 输出经清洗后条件写入数据库——自动生成不会覆盖手动标题。

use std::{
    collections::HashSet,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::{
    domain::agent::{
        AgentEvent, Conversation, ConversationSummary, Message, MessageRole, TitleSource,
    },
    infrastructure::{
        agent::router::{ChatMessage, chat_completion},
        db::Database,
    },
};

use super::{gateway::GatewayRuntime, stream::StreamHub};

/// 标题总结请求的预算。短任务，超时直接放弃，不重试。
pub const TITLE_MODEL_TIMEOUT: Duration = Duration::from_secs(15);
/// 生成标题的长度上限，与首条消息截断保持一致。
pub const TITLE_MAX_CHARS: usize = 24;
/// 发给模型的用户消息裁剪上限：一轮问答足够，不把整段长文塞进去。
const USER_INPUT_MAX_CHARS: usize = 500;
const ASSISTANT_INPUT_MAX_CHARS: usize = 1_500;

const TITLE_SYSTEM_PROMPT: &str = "你是对话标题生成助手。根据用户与助手的一轮问答，用简体中文生成一个简洁、准确的会话标题，长度 8 到 20 个字。只输出标题本身，不要加引号、书名号、Markdown 符号或「标题：」之类的前缀。";

/// 可注入的标题模型，生产走 Router，测试用假实现。
pub trait TitleModel: Send + Sync {
    fn complete<'a>(
        &'a self,
        model: &'a str,
        messages: &'a [ChatMessage],
    ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;
}

/// 标题生成服务：持有数据库、事件出口与模型入口。
pub struct TitleService {
    database: Database,
    hub: StreamHub,
    gateway: Option<Arc<GatewayRuntime>>,
    /// 测试注入；为 `None` 时走 `gateway` 的 `/v1/chat/completions`。
    model: Option<Arc<dyn TitleModel>>,
    /// 同一会话同时只跑一个标题任务，避免自动与手动并发打两次模型。
    inflight: Mutex<HashSet<String>>,
}

impl TitleService {
    pub fn new(database: Database, hub: StreamHub) -> Self {
        Self {
            database,
            hub,
            gateway: None,
            model: None,
            inflight: Mutex::new(HashSet::new()),
        }
    }

    pub fn with_gateway(mut self, gateway: Arc<GatewayRuntime>) -> Self {
        self.gateway = Some(gateway);
        self
    }

    pub fn with_model(mut self, model: Arc<dyn TitleModel>) -> Self {
        self.model = Some(model);
        self
    }

    /// 首轮完成后的自动生成：后台跑，不阻塞收尾。
    pub fn spawn_auto(self: &Arc<Self>, conversation_id: String) {
        if !self.try_begin(&conversation_id) {
            return;
        }
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let _ = service.generate(&conversation_id, false).await;
            service.finish(&conversation_id);
        });
    }

    /// 手动重新生成：允许覆盖手动标题；失败或已有任务在跑时返回 `None`。
    pub async fn regenerate(&self, conversation_id: &str) -> Option<ConversationSummary> {
        if !self.try_begin(conversation_id) {
            return None;
        }
        let result = self.generate(conversation_id, true).await;
        self.finish(conversation_id);
        result
    }

    async fn generate(
        &self,
        conversation_id: &str,
        allow_manual: bool,
    ) -> Option<ConversationSummary> {
        let conversation = self
            .database
            .agent_conversations()
            .get(conversation_id)
            .ok()??;
        if !allow_manual && conversation.title_source == TitleSource::Manual {
            return None;
        }
        let messages = self
            .database
            .agent_messages()
            .first_turn(conversation_id)
            .ok()?;
        let input = collect_title_input(&messages)?;
        let prompt = build_title_messages(&input);
        let raw = self.complete(&conversation, &prompt).await?;
        let title = clean_title(&raw);
        if title.is_empty() {
            return None;
        }
        let updated = self
            .database
            .agent_conversations()
            .set_generated_title(conversation_id, &title, allow_manual)
            .ok()?;
        if !updated {
            return None;
        }
        let summary = self
            .database
            .agent_conversations()
            .summary(conversation_id)
            .ok()??;
        self.hub.send(AgentEvent::TitleUpdated {
            conversation_id: conversation_id.to_owned(),
            title: summary.title.clone(),
            title_source: summary.title_source,
        });
        Some(summary)
    }

    /// 调模型：优先用注入的假实现；否则取网关当前入口，模型沿用会话模型，
    /// 会话模型为空时回退到网关列出的第一个模型。网关未就绪直接放弃。
    async fn complete(
        &self,
        conversation: &Conversation,
        messages: &[ChatMessage],
    ) -> Option<String> {
        if let Some(model) = &self.model {
            let model_name = match conversation.model.trim() {
                "" => "default",
                name => name,
            };
            return model.complete(model_name, messages).await.ok();
        }
        let gateway = self.gateway.as_ref()?;
        let endpoint = gateway.endpoint().await;
        if !endpoint.ready {
            return None;
        }
        let model = match conversation.model.trim() {
            "" => endpoint.first_model()?.to_owned(),
            name => name.to_owned(),
        };
        chat_completion(&endpoint, &model, messages, TITLE_MODEL_TIMEOUT)
            .await
            .ok()
    }

    fn try_begin(&self, conversation_id: &str) -> bool {
        let mut inflight = self
            .inflight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inflight.insert(conversation_id.to_owned())
    }

    fn finish(&self, conversation_id: &str) {
        let mut inflight = self
            .inflight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inflight.remove(conversation_id);
    }
}

/// 首轮总结输入：裁剪后的用户原话与助手正文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleInput {
    pub user: String,
    pub assistant: Option<String>,
}

/// 从首轮消息里取正文。没有用户消息时返回 `None`；助手没有正文时只发用户那句。
pub fn collect_title_input(messages: &[Message]) -> Option<TitleInput> {
    let user = messages
        .iter()
        .find(|message| message.role == MessageRole::User)
        .map(|message| message.content.trim())
        .filter(|content| !content.is_empty())?;
    let assistant = messages
        .iter()
        .find(|message| message.role == MessageRole::Assistant)
        .map(|message| message.content.trim())
        .filter(|content| !content.is_empty())
        .map(|content| clip_chars(content, ASSISTANT_INPUT_MAX_CHARS));
    Some(TitleInput {
        user: clip_chars(user, USER_INPUT_MAX_CHARS),
        assistant,
    })
}

/// 组装发给模型的 system + user 消息。
pub fn build_title_messages(input: &TitleInput) -> Vec<ChatMessage> {
    let assistant = input.assistant.as_deref().unwrap_or("（暂无回答）");
    vec![
        ChatMessage::system(TITLE_SYSTEM_PROMPT),
        ChatMessage::user(format!(
            "用户：{}\n\n助手：{}\n\n请只输出会话标题。",
            input.user, assistant
        )),
    ]
}

/// 清洗模型输出：取首个非空行，去掉标题前缀、Markdown 包裹与首尾引号，
/// 保留标点，按标题上限裁剪；清洗后为空表示生成失败。
pub fn clean_title(raw: &str) -> String {
    let Some(line) = raw.lines().map(str::trim).find(|line| !line.is_empty()) else {
        return String::new();
    };
    let mut title = line.to_owned();
    loop {
        let before = title.clone();
        title = title
            .trim()
            .trim_start_matches(['#', '>'])
            .trim()
            .to_owned();
        for prefix in ["- ", "* ", "标题：", "标题:", "Title:", "title:"] {
            if let Some(rest) = title.strip_prefix(prefix) {
                title = rest.trim().to_owned();
            }
        }
        title = strip_wrapping(&title);
        if title == before {
            break;
        }
    }
    title = title
        .trim_matches(|character| matches!(character, '*' | '`' | '"' | '\''))
        .trim()
        .to_owned();
    if title.is_empty() {
        return String::new();
    }
    clip_title(&title, TITLE_MAX_CHARS)
}

fn strip_wrapping(text: &str) -> String {
    const PAIRS: [(char, char); 8] = [
        ('"', '"'),
        ('\'', '\''),
        ('“', '”'),
        ('‘', '’'),
        ('「', '」'),
        ('『', '』'),
        ('《', '》'),
        ('`', '`'),
    ];
    let mut current = text.trim().to_owned();
    loop {
        let chars: Vec<char> = current.chars().collect();
        if chars.len() < 2 {
            return current;
        }
        let mut stripped = false;
        for (open, close) in PAIRS {
            if chars.first() == Some(&open) && chars.last() == Some(&close) {
                current = chars[1..chars.len() - 1]
                    .iter()
                    .collect::<String>()
                    .trim()
                    .to_owned();
                stripped = true;
                break;
            }
        }
        if !stripped {
            return current;
        }
    }
}

/// 按字符数裁剪，不切半个字；超长时补省略号。
fn clip_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

/// 标题裁剪：保留最多 `max_chars` 个字符，超出时末尾换成省略号。
fn clip_title(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(max_chars).collect();
    clipped.push('…');
    clipped
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::{
        application::agent::stream::EventSink,
        domain::agent::{MessageStatus, NewConversation, NewMessage, StreamBatch, TitleSource},
    };

    #[derive(Default)]
    struct CollectingSink {
        batches: Mutex<Vec<StreamBatch>>,
    }

    impl EventSink for CollectingSink {
        fn emit(&self, batch: &StreamBatch) {
            self.batches
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(batch.clone());
        }
    }

    struct FakeModel {
        reply: Result<String, String>,
        calls: AtomicUsize,
        last_prompt: Mutex<String>,
        last_model: Mutex<String>,
    }

    impl FakeModel {
        fn ok(reply: &str) -> Arc<Self> {
            Arc::new(Self {
                reply: Ok(reply.to_owned()),
                calls: AtomicUsize::new(0),
                last_prompt: Mutex::new(String::new()),
                last_model: Mutex::new(String::new()),
            })
        }

        fn err(message: &str) -> Arc<Self> {
            Arc::new(Self {
                reply: Err(message.to_owned()),
                calls: AtomicUsize::new(0),
                last_prompt: Mutex::new(String::new()),
                last_model: Mutex::new(String::new()),
            })
        }
    }

    impl TitleModel for FakeModel {
        fn complete<'a>(
            &'a self,
            model: &'a str,
            messages: &'a [ChatMessage],
        ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>> {
            Box::pin(async move {
                self.calls.fetch_add(1, Ordering::SeqCst);
                *self.last_model.lock().unwrap() = model.to_owned();
                *self.last_prompt.lock().unwrap() = messages
                    .iter()
                    .map(|message| message.content.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                self.reply.clone()
            })
        }
    }

    fn seed_conversation(database: &Database, model: &str, title: &str) -> String {
        let conversation = database
            .agent_conversations()
            .create(NewConversation {
                provider_id: "fake".into(),
                model: model.into(),
                title: title.into(),
            })
            .expect("conversation");
        conversation.id
    }

    fn seed_first_turn(database: &Database, conversation_id: &str, user: &str, assistant: &str) {
        database
            .agent_messages()
            .create(NewMessage {
                conversation_id: conversation_id.into(),
                role: MessageRole::User,
                content: user.into(),
                status: MessageStatus::Complete,
            })
            .expect("user");
        let reply = database
            .agent_messages()
            .create(NewMessage {
                conversation_id: conversation_id.into(),
                role: MessageRole::Assistant,
                content: String::new(),
                status: MessageStatus::Streaming,
            })
            .expect("assistant");
        database
            .agent_messages()
            .finalize(
                &reply.id,
                MessageStatus::Complete,
                assistant,
                Some("end_turn"),
                None,
            )
            .expect("finalize");
    }

    fn service(
        database: &Database,
        sink: Arc<CollectingSink>,
        model: Arc<dyn TitleModel>,
    ) -> Arc<TitleService> {
        let hub = StreamHub::start_in_current_runtime(sink);
        Arc::new(TitleService::new(database.clone(), hub).with_model(model))
    }

    async fn wait_for_event(sink: &CollectingSink) -> Option<AgentEvent> {
        for _ in 0..100 {
            if let Some(event) = sink
                .batches
                .lock()
                .unwrap()
                .iter()
                .flat_map(|batch| batch.events.iter())
                .find(|event| matches!(event, AgentEvent::TitleUpdated { .. }))
            {
                return Some(event.clone());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        None
    }

    #[test]
    fn clean_title_strips_wrappers_prefixes_and_keeps_punctuation() {
        assert_eq!(clean_title("「整理本周待办」"), "整理本周待办");
        assert_eq!(
            clean_title("“周报：本周进展与风险”"),
            "周报：本周进展与风险"
        );
        assert_eq!(clean_title("标题：番茄工作法实践"), "番茄工作法实践");
        assert_eq!(clean_title("**Weekly Review**\n第二行"), "Weekly Review");
        assert_eq!(clean_title("# 会话标题"), "会话标题");
        assert_eq!(clean_title("  \n\n  "), "");
        assert_eq!(clean_title("```"), "");
    }

    #[test]
    fn clean_title_caps_length() {
        let long = "字".repeat(40);
        let title = clean_title(&long);
        assert_eq!(title.chars().count(), TITLE_MAX_CHARS + 1);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn input_uses_only_first_turn_text_and_clips() {
        let messages = vec![
            Message {
                id: "u1".into(),
                conversation_id: "c1".into(),
                seq: 1,
                role: MessageRole::User,
                content: "问".repeat(800),
                status: MessageStatus::Complete,
                stop_reason: None,
                error_code: None,
                created_at: String::new(),
                parts: Vec::new(),
            },
            Message {
                id: "a1".into(),
                conversation_id: "c1".into(),
                seq: 2,
                role: MessageRole::Assistant,
                content: "答".repeat(3_000),
                status: MessageStatus::Complete,
                stop_reason: None,
                error_code: None,
                created_at: String::new(),
                parts: Vec::new(),
            },
        ];
        let input = collect_title_input(&messages).expect("input");
        assert_eq!(input.user.chars().count(), USER_INPUT_MAX_CHARS);
        assert_eq!(
            input.assistant.as_deref().map(|text| text.chars().count()),
            Some(ASSISTANT_INPUT_MAX_CHARS)
        );
        assert!(input.user.ends_with('…'));

        let prompt = build_title_messages(&input);
        assert_eq!(prompt.len(), 2);
        assert_eq!(prompt[0].role, "system");
        assert!(prompt[1].content.contains("用户："));
        assert!(prompt[1].content.contains("助手："));
        assert!(!prompt[1].content.contains("第二行"));
    }

    #[test]
    fn missing_user_message_yields_no_input() {
        assert!(collect_title_input(&[]).is_none());
        let assistant_only = vec![Message {
            id: "a1".into(),
            conversation_id: "c1".into(),
            seq: 1,
            role: MessageRole::Assistant,
            content: "只有回答".into(),
            status: MessageStatus::Complete,
            stop_reason: None,
            error_code: None,
            created_at: String::new(),
            parts: Vec::new(),
        }];
        assert!(collect_title_input(&assistant_only).is_none());
    }

    #[tokio::test]
    async fn generates_and_emits_title_after_first_turn() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database, "m1", "新对话");
        seed_first_turn(
            &database,
            &conversation_id,
            "帮我整理本周待办",
            "好的，这是本周待办清单",
        );
        database
            .agent_conversations()
            .adopt_title_from_first_message(&conversation_id, "帮我整理本周待办")
            .expect("adopt");
        let sink = Arc::new(CollectingSink::default());
        let model = FakeModel::ok("「整理本周待办清单」");
        let service = service(&database, sink.clone(), model.clone());

        let summary = service
            .generate(&conversation_id, false)
            .await
            .expect("title generated");
        assert_eq!(summary.title, "整理本周待办清单");
        assert_eq!(summary.title_source, TitleSource::Generated);
        assert_eq!(model.calls.load(Ordering::SeqCst), 1);
        assert_eq!(*model.last_model.lock().unwrap(), "m1");
        assert!(
            model
                .last_prompt
                .lock()
                .unwrap()
                .contains("帮我整理本周待办")
        );

        let event = wait_for_event(&sink).await.expect("title event");
        match event {
            AgentEvent::TitleUpdated {
                conversation_id: id,
                title,
                title_source,
            } => {
                assert_eq!(id, conversation_id);
                assert_eq!(title, "整理本周待办清单");
                assert_eq!(title_source, TitleSource::Generated);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn failure_keeps_truncated_title_and_emits_nothing() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database, "m1", "新对话");
        seed_first_turn(&database, &conversation_id, "帮我整理本周待办", "好的");
        database
            .agent_conversations()
            .adopt_title_from_first_message(&conversation_id, "帮我整理本周待办")
            .expect("adopt");
        let sink = Arc::new(CollectingSink::default());
        let service = service(&database, sink.clone(), FakeModel::err("timeout"));

        assert!(service.generate(&conversation_id, false).await.is_none());
        let conversation = database
            .agent_conversations()
            .get(&conversation_id)
            .unwrap()
            .unwrap();
        assert_eq!(conversation.title, "帮我整理本周待办");
        assert_eq!(conversation.title_source, TitleSource::FirstMessage);
        assert!(wait_for_event(&sink).await.is_none());
    }

    #[tokio::test]
    async fn empty_cleaned_title_is_treated_as_failure() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database, "m1", "新对话");
        seed_first_turn(&database, &conversation_id, "问", "答");
        let sink = Arc::new(CollectingSink::default());
        let service = service(&database, sink.clone(), FakeModel::ok("  \n 「」 "));

        assert!(service.generate(&conversation_id, false).await.is_none());
        let conversation = database
            .agent_conversations()
            .get(&conversation_id)
            .unwrap()
            .unwrap();
        assert_eq!(conversation.title, "新对话");
        assert_eq!(conversation.title_source, TitleSource::FirstMessage);
    }

    #[tokio::test]
    async fn auto_generation_does_not_overwrite_manual_title() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database, "m1", "新对话");
        seed_first_turn(&database, &conversation_id, "问", "答");
        database
            .agent_conversations()
            .rename_title(&conversation_id, "手动标题")
            .unwrap()
            .expect("renamed");
        let sink = Arc::new(CollectingSink::default());
        let model = FakeModel::ok("模型标题");
        let service = service(&database, sink.clone(), model.clone());

        assert!(service.generate(&conversation_id, false).await.is_none());
        assert_eq!(
            model.calls.load(Ordering::SeqCst),
            0,
            "手动标题时不该调模型"
        );
        let conversation = database
            .agent_conversations()
            .get(&conversation_id)
            .unwrap()
            .unwrap();
        assert_eq!(conversation.title, "手动标题");
        assert_eq!(conversation.title_source, TitleSource::Manual);
    }

    #[tokio::test]
    async fn manual_regeneration_may_replace_manual_title() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database, "m1", "新对话");
        seed_first_turn(&database, &conversation_id, "问", "答");
        database
            .agent_conversations()
            .rename_title(&conversation_id, "手动标题")
            .unwrap()
            .expect("renamed");
        let sink = Arc::new(CollectingSink::default());
        let service = service(&database, sink.clone(), FakeModel::ok("重新生成的标题"));

        let summary = service
            .regenerate(&conversation_id)
            .await
            .expect("regenerated");
        assert_eq!(summary.title, "重新生成的标题");
        assert_eq!(summary.title_source, TitleSource::Generated);
        assert!(wait_for_event(&sink).await.is_some());
    }

    /// 第一次调用会阻塞住的假实现：进入 `complete` 后通知测试，等测试放行才返回；
    /// 之后的调用直接返回。
    struct GatedModel {
        calls: AtomicUsize,
        started: tokio::sync::Notify,
        release: tokio::sync::Notify,
    }

    impl TitleModel for GatedModel {
        fn complete<'a>(
            &'a self,
            _model: &'a str,
            _messages: &'a [ChatMessage],
        ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>> {
            Box::pin(async move {
                if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    self.started.notify_one();
                    self.release.notified().await;
                }
                Ok("生成中的标题".to_owned())
            })
        }
    }

    #[tokio::test]
    async fn regenerate_returns_none_while_generation_is_inflight() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database, "m1", "新对话");
        seed_first_turn(&database, &conversation_id, "问", "答");
        let sink = Arc::new(CollectingSink::default());
        let model = Arc::new(GatedModel {
            calls: AtomicUsize::new(0),
            started: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        let service = service(&database, sink.clone(), model.clone());

        service.spawn_auto(conversation_id.clone());
        model.started.notified().await;

        // 自动任务还在跑：手动重新生成不排队、不并发打第二次模型，直接返回 None。
        assert!(service.regenerate(&conversation_id).await.is_none());

        model.release.notify_one();
        let event = wait_for_event(&sink).await.expect("title event");
        match event {
            AgentEvent::TitleUpdated { title, .. } => assert_eq!(title, "生成中的标题"),
            other => panic!("unexpected event: {other:?}"),
        }
        // 事件发出后后台任务才从 inflight 摘除，等它收尾再验证锁已释放。
        for _ in 0..100 {
            if service
                .inflight
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_empty()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        let summary = service
            .regenerate(&conversation_id)
            .await
            .expect("regenerate after release");
        assert_eq!(summary.title, "生成中的标题");
    }

    #[tokio::test]
    async fn missing_gateway_degrades_silently() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database, "m1", "新对话");
        seed_first_turn(&database, &conversation_id, "问", "答");
        let sink = Arc::new(CollectingSink::default());
        let hub = StreamHub::start_in_current_runtime(sink.clone());
        let service = Arc::new(TitleService::new(database.clone(), hub));

        assert!(service.regenerate(&conversation_id).await.is_none());
        let conversation = database
            .agent_conversations()
            .get(&conversation_id)
            .unwrap()
            .unwrap();
        assert_eq!(conversation.title, "新对话");
    }
}
