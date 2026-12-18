// 假 agent 只在 `fixtures` feature 下编译，测试跟着它一起门控：
// 不带 feature 时这个文件编成空 crate，`cargo test` 仍然能过。
#![cfg(feature = "fixtures")]

//! M1 端到端：假 agent → ACP client → 归一化事件 → 16ms 合帧 → 落库。
//!
//! 三个必须覆盖的场景：正常流式、取消、中途崩溃。它们跑的都是真进程，
//! 只是把 `opencode acp` 换成了 `fake-acp-agent`——这正是 M1 的意义。

use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use tomatodesk_lib::{
    application::agent::{
        AgentError, AgentRuntime, EventSink, StreamHub, TitleModel, TurnTimeouts,
        context::SNAPSHOT_VERSION,
    },
    domain::agent::{
        AgentEvent, HarnessKind, McpInjection, MessagePartKind, MessageStatus, ProbeStatus,
        Provider, ProviderEndpoint, ProviderKind, StreamBatch, TitleSource,
    },
    infrastructure::{agent::router::ChatMessage, db::Database},
};

const FAKE_AGENT: &str = env!("CARGO_BIN_EXE_fake-acp-agent");
const PROVIDER_ID: &str = "fake";

#[derive(Default)]
struct CollectingSink {
    batches: Mutex<Vec<StreamBatch>>,
}

impl CollectingSink {
    fn batches(&self) -> Vec<StreamBatch> {
        self.batches.lock().expect("lock").clone()
    }

    fn events(&self) -> Vec<AgentEvent> {
        self.batches()
            .into_iter()
            .flat_map(|batch| batch.events)
            .collect()
    }

    fn text(&self) -> String {
        self.batches()
            .iter()
            .flat_map(|batch| batch.parts.iter())
            .filter(|part| part.kind == "text")
            .map(|part| part.text.clone())
            .collect()
    }

    fn has_event(&self, predicate: impl Fn(&AgentEvent) -> bool) -> bool {
        self.events().iter().any(predicate)
    }
}

impl EventSink for CollectingSink {
    fn emit(&self, batch: &StreamBatch) {
        self.batches.lock().expect("lock").push(batch.clone());
    }
}

struct Harness {
    runtime: Arc<AgentRuntime>,
    sink: Arc<CollectingSink>,
    database: Database,
    conversation_id: String,
}

impl Harness {
    fn new(args: &[&str]) -> Self {
        Self::build(args, None, None)
    }

    /// 静默预算调到毫秒级：两条「卡住」用例不该真等 45 秒。
    fn with_timeouts(args: &[&str], timeouts: TurnTimeouts) -> Self {
        Self::build(args, Some(timeouts), None)
    }

    fn with_title_model(args: &[&str], model: Arc<dyn TitleModel>) -> Self {
        Self::build(args, None, Some(model))
    }

    fn build(
        args: &[&str],
        timeouts: Option<TurnTimeouts>,
        title_model: Option<Arc<dyn TitleModel>>,
    ) -> Self {
        let database = Database::in_memory().expect("database");
        let provider = Provider {
            id: PROVIDER_ID.to_owned(),
            kind: ProviderKind::Acp,
            harness: HarnessKind::Custom,
            label: "假 Agent".to_owned(),
            command: FAKE_AGENT.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            // 每个测试一个沙箱目录，避免并行测试互相踩。
            cwd: std::env::temp_dir()
                .join(format!("tomatodesk-agent-test-{}", uuid::Uuid::new_v4()))
                .to_string_lossy()
                .into_owned(),
            env: Vec::new(),
            endpoint: ProviderEndpoint::Chat,
            mcp_injection: McpInjection::Acp,
            readonly: true,
            enabled: true,
            probe_status: ProbeStatus::Unknown,
            last_error: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        database
            .agent_providers()
            .upsert(&provider)
            .expect("provider");

        let sink = Arc::new(CollectingSink::default());
        let hub = StreamHub::start_in_current_runtime(sink.clone());
        let sandbox_root =
            std::env::temp_dir().join(format!("tomatodesk-agent-sandbox-{}", uuid::Uuid::new_v4()));
        let runtime = match timeouts {
            Some(timeouts) => {
                AgentRuntime::new(database.clone(), hub, sandbox_root).with_turn_timeouts(timeouts)
            }
            None => AgentRuntime::new(database.clone(), hub, sandbox_root),
        };
        let runtime = match title_model {
            Some(model) => runtime.with_title_model(model),
            None => runtime,
        };
        let runtime = Arc::new(runtime);
        let conversation = runtime
            .create_conversation(Some(PROVIDER_ID), None)
            .expect("conversation should be created");

        Self {
            runtime,
            sink,
            database,
            conversation_id: conversation.id,
        }
    }

    async fn wait_for(&self, predicate: impl Fn(&Self) -> bool, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if predicate(self) {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn message(&self, id: &str) -> tomatodesk_lib::domain::agent::Message {
        self.database
            .agent_messages()
            .get(id)
            .expect("query")
            .expect("message should exist")
    }
}

#[tokio::test]
async fn streams_reply_and_completes() {
    let harness = Harness::new(&["--delay-ms", "1"]);
    let assistant = harness
        .runtime
        .send(&harness.conversation_id, "我最近收了什么".into())
        .await
        .expect("send should be accepted");

    let completed = harness
        .wait_for(
            |harness| {
                harness
                    .sink
                    .has_event(|event| matches!(event, AgentEvent::TurnCompleted { .. }))
            },
            Duration::from_secs(20),
        )
        .await;
    assert!(completed, "应在超时前收到 turn.completed");

    assert!(
        harness
            .sink
            .has_event(|event| matches!(event, AgentEvent::SessionReady { .. })),
        "握手成功要先发 session.ready"
    );

    let stored = harness.message(&assistant.id);
    assert_eq!(stored.status, MessageStatus::Complete);
    assert_eq!(stored.stop_reason.as_deref(), Some("end_turn"));
    assert!(!stored.content.is_empty(), "正文应已落库");
    assert!(
        stored
            .parts
            .iter()
            .any(|part| part.kind == MessagePartKind::ToolCall),
        "工具调用要作为分片留档"
    );

    // 合帧生效：正文批次远少于字数（假 agent 一次只吐一个字）。
    let text_batches = harness
        .sink
        .batches()
        .iter()
        .filter(|batch| !batch.parts.is_empty())
        .count();
    let characters = stored.content.chars().count();
    assert!(
        text_batches < characters / 2,
        "合帧应把 {characters} 个字压成少数几批，实际 {text_batches} 批"
    );

    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn cancel_keeps_partial_reply() {
    let harness = Harness::new(&["--delay-ms", "5"]);
    let assistant = harness
        .runtime
        .send(&harness.conversation_id, "讲一段长话".into())
        .await
        .expect("send should be accepted");

    let started = harness
        .wait_for(
            |harness| harness.sink.text().chars().count() >= 8,
            Duration::from_secs(20),
        )
        .await;
    assert!(started, "应先收到若干字再取消");

    harness
        .runtime
        .cancel(&harness.conversation_id)
        .await
        .expect("cancel should settle");

    let stored = harness.message(&assistant.id);
    assert_eq!(
        stored.status,
        MessageStatus::Interrupted,
        "取消后应是 interrupted"
    );
    assert_eq!(stored.stop_reason.as_deref(), Some("cancelled"));
    assert!(!stored.content.is_empty(), "已生成的内容要保留");

    harness.runtime.shutdown().await;
}

/// 卡在第一帧之前：模型没有任何输出。这条以前会永远转圈，只能用户手动取消。
#[tokio::test]
async fn silent_harness_fails_before_the_first_chunk() {
    let harness = Harness::with_timeouts(
        &["--delay-ms", "1", "--stall-first-ms", "5000"],
        TurnTimeouts {
            first_chunk: Duration::from_millis(200),
            idle: Duration::from_secs(30),
        },
    );
    let assistant = harness
        .runtime
        .send(&harness.conversation_id, "在吗".into())
        .await
        .expect("send should be accepted");

    let failed = harness
        .wait_for(
            |harness| {
                harness
                    .sink
                    .has_event(|event| matches!(event, AgentEvent::TurnFailed { .. }))
            },
            Duration::from_secs(10),
        )
        .await;
    assert!(failed, "首块预算用完应发出 turn.failed");

    let stored = harness.message(&assistant.id);
    assert_eq!(stored.status, MessageStatus::Failed);
    assert_eq!(
        stored.error_code.as_deref(),
        Some("timeout"),
        "超时要落到稳定的 error_code，前端据此选文案"
    );
    assert!(
        stored.content.is_empty(),
        "一个字都没收到，不该凭空写出正文"
    );

    let message = harness
        .sink
        .events()
        .into_iter()
        .find_map(|event| match event {
            AgentEvent::TurnFailed { message, .. } => Some(message),
            _ => None,
        })
        .expect("turn.failed 带文案");
    assert!(
        message.contains("没有开始响应"),
        "文案要说清是模型没开始，而不是「已取消」，实际：{message}"
    );

    harness.runtime.shutdown().await;
}

/// 中途卡住：已经吐了一些字，然后长时间没有任何 update。
#[tokio::test]
async fn stalled_between_chunks_fails_as_idle() {
    let harness = Harness::with_timeouts(
        &["--delay-ms", "1", "--stall-gap-ms", "5000"],
        TurnTimeouts {
            first_chunk: Duration::from_secs(30),
            idle: Duration::from_millis(300),
        },
    );
    let assistant = harness
        .runtime
        .send(&harness.conversation_id, "讲一段长话".into())
        .await
        .expect("send should be accepted");

    let failed = harness
        .wait_for(
            |harness| {
                harness
                    .sink
                    .has_event(|event| matches!(event, AgentEvent::TurnFailed { .. }))
            },
            Duration::from_secs(10),
        )
        .await;
    assert!(failed, "块间预算用完应发出 turn.failed");

    let stored = harness.message(&assistant.id);
    assert_eq!(stored.status, MessageStatus::Failed);
    assert_eq!(stored.error_code.as_deref(), Some("timeout"));
    assert!(!stored.content.is_empty(), "卡住之前已经吐出来的字要保留");

    let message = harness
        .sink
        .events()
        .into_iter()
        .find_map(|event| match event {
            AgentEvent::TurnFailed { message, .. } => Some(message),
            _ => None,
        })
        .expect("turn.failed 带文案");
    assert!(
        message.contains("没有新输出"),
        "块间超时的文案要和「首块超时」区分开，实际：{message}"
    );

    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn crash_marks_message_failed() {
    let harness = Harness::new(&["--delay-ms", "1", "--crash-at", "5"]);
    let assistant = harness
        .runtime
        .send(&harness.conversation_id, "随便说点什么".into())
        .await
        .expect("send should be accepted");

    let failed = harness
        .wait_for(
            |harness| {
                harness
                    .sink
                    .has_event(|event| matches!(event, AgentEvent::TurnFailed { .. }))
            },
            Duration::from_secs(20),
        )
        .await;
    assert!(failed, "进程中途退出应发出 turn.failed");

    let stored = harness.message(&assistant.id);
    assert_eq!(stored.status, MessageStatus::Failed);
    assert_eq!(stored.error_code.as_deref(), Some("harness_exited"));

    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn stderr_flood_does_not_block_handshake() {
    // 1MB stderr：客户端不排空的话管道写满，握手会卡住直到超时。
    let harness = Harness::new(&["--delay-ms", "1", "--stderr-bytes", "1048576"]);
    let assistant = harness
        .runtime
        .send(&harness.conversation_id, "压一下 stderr".into())
        .await
        .expect("send should be accepted");

    let completed = harness
        .wait_for(
            |harness| {
                harness
                    .sink
                    .has_event(|event| matches!(event, AgentEvent::TurnCompleted { .. }))
            },
            Duration::from_secs(20),
        )
        .await;
    assert!(completed, "stderr 写满 1MB 不应影响握手与出字");

    let stored = harness.message(&assistant.id);
    assert_eq!(stored.status, MessageStatus::Complete);

    harness.runtime.shutdown().await;
}

struct FixedTitleModel {
    reply: String,
}

impl TitleModel for FixedTitleModel {
    fn complete<'a>(
        &'a self,
        _model: &'a str,
        _messages: &'a [ChatMessage],
    ) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>> {
        let reply = self.reply.clone();
        Box::pin(async move { Ok(reply) })
    }
}

/// 首轮完成后自动总结一次标题，并发出 title.updated；第二轮不再触发。
#[tokio::test]
async fn first_turn_generates_title_once() {
    let harness = Harness::with_title_model(
        &["--delay-ms", "1"],
        Arc::new(FixedTitleModel {
            reply: "「自动总结的标题」".into(),
        }),
    );
    harness
        .runtime
        .send(&harness.conversation_id, "我最近收了什么".into())
        .await
        .expect("send should be accepted");

    let titled = harness
        .wait_for(
            |harness| {
                harness
                    .sink
                    .has_event(|event| matches!(event, AgentEvent::TitleUpdated { .. }))
            },
            Duration::from_secs(20),
        )
        .await;
    assert!(titled, "首轮完成后应发出 title.updated");

    let summary = harness
        .database
        .agent_conversations()
        .summary(&harness.conversation_id)
        .expect("summary")
        .expect("conversation");
    assert_eq!(summary.title, "自动总结的标题");
    assert_eq!(summary.title_source, TitleSource::Generated);

    let second = harness
        .runtime
        .send(&harness.conversation_id, "再问一句".into())
        .await
        .expect("second send");
    let second_completed = harness
        .wait_for(
            |harness| {
                harness.sink.has_event(|event| {
                    matches!(event, AgentEvent::TurnCompleted { message_id, .. } if message_id == &second.id)
                })
            },
            Duration::from_secs(20),
        )
        .await;
    assert!(second_completed);
    // 给后台标题任务一点时间（不应有任务被触发）。
    tokio::time::sleep(Duration::from_millis(100)).await;
    let summary = harness
        .database
        .agent_conversations()
        .summary(&harness.conversation_id)
        .expect("summary")
        .expect("conversation");
    assert_eq!(summary.title, "自动总结的标题");

    harness.runtime.shutdown().await;
}

/// 首轮被取消后重试成功：重试的那条才是第一条完成的回复，仍应自动总结一次标题。
#[tokio::test]
async fn retry_after_cancelled_first_turn_generates_title() {
    let harness = Harness::with_title_model(
        &["--delay-ms", "5"],
        Arc::new(FixedTitleModel {
            reply: "「重试后的标题」".into(),
        }),
    );
    let first = harness
        .runtime
        .send(&harness.conversation_id, "讲一段长话".into())
        .await
        .expect("send should be accepted");
    let started = harness
        .wait_for(
            |harness| harness.sink.text().chars().count() >= 8,
            Duration::from_secs(20),
        )
        .await;
    assert!(started, "应先收到若干字再取消");

    harness
        .runtime
        .cancel(&harness.conversation_id)
        .await
        .expect("cancel should settle");
    assert_eq!(
        harness.message(&first.id).status,
        MessageStatus::Interrupted
    );
    assert!(
        !harness
            .sink
            .has_event(|event| matches!(event, AgentEvent::TitleUpdated { .. })),
        "取消不触发标题总结"
    );

    harness
        .runtime
        .send(&harness.conversation_id, "讲一段长话".into())
        .await
        .expect("retry should be accepted");
    let titled = harness
        .wait_for(
            |harness| {
                harness
                    .sink
                    .has_event(|event| matches!(event, AgentEvent::TitleUpdated { .. }))
            },
            Duration::from_secs(20),
        )
        .await;
    assert!(titled, "重试成功后应发出 title.updated");

    let summary = harness
        .database
        .agent_conversations()
        .summary(&harness.conversation_id)
        .expect("summary")
        .expect("conversation");
    assert_eq!(summary.title, "重试后的标题");
    assert_eq!(summary.title_source, TitleSource::Generated);

    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn probe_reports_ok_for_working_harness() {
    let harness = Harness::new(&["--delay-ms", "1"]);
    let providers = harness.runtime.probe().await.expect("probe should run");
    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0].probe_status, ProbeStatus::Ok);
    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn probe_reports_missing_for_unknown_binary() {
    let harness = Harness::new(&["--delay-ms", "1"]);
    let mut provider = harness
        .database
        .agent_providers()
        .get(PROVIDER_ID)
        .expect("query")
        .expect("provider");
    provider.command = "tomatodesk-nonexistent-harness".to_owned();
    harness
        .database
        .agent_providers()
        .upsert(&provider)
        .expect("upsert");

    let providers = harness.runtime.probe().await.expect("probe should run");
    assert_eq!(providers[0].probe_status, ProbeStatus::Missing);
    assert!(providers[0].last_error.is_some(), "要留下可读原因");

    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn restart_turns_leftover_streaming_into_interrupted() {
    // 模拟「流式过程中应用被杀」：库里留着 streaming，启动时统一收成 interrupted。
    let harness = Harness::new(&["--delay-ms", "1"]);
    let leftover = harness
        .database
        .agent_messages()
        .create(tomatodesk_lib::domain::agent::NewMessage {
            conversation_id: harness.conversation_id.clone(),
            role: tomatodesk_lib::domain::agent::MessageRole::Assistant,
            content: "半截回复".into(),
            status: MessageStatus::Streaming,
        })
        .expect("leftover message");

    let changed = harness.runtime.recover_interrupted().expect("recover");
    assert_eq!(changed, 1);

    let stored = harness.message(&leftover.id);
    assert_eq!(stored.status, MessageStatus::Interrupted);
    assert_eq!(stored.error_code.as_deref(), Some("interrupted_by_restart"));
    assert_eq!(stored.content, "半截回复", "已生成的内容不能丢");

    harness.runtime.shutdown().await;
}

/// 会话重放：harness 进程没了（Desk 重启、进程崩溃）之后，下一条 prompt 要带上历史。
///
/// 没有这一步，「多轮」只是假象：`loadSession` 是 false，新进程对上一轮一无所知。
#[tokio::test]
async fn fresh_harness_receives_the_previous_turns() {
    let harness = Harness::new(&["--delay-ms", "1"]);
    let first = harness
        .runtime
        .send(&harness.conversation_id, "第一轮问题".into())
        .await
        .expect("send should be accepted");
    assert!(
        harness
            .wait_for(
                |harness| harness.message(&first.id).status == MessageStatus::Complete,
                Duration::from_secs(10)
            )
            .await,
        "第一轮应当完成"
    );

    // 模拟 Desk 重启：会话表清空，下一轮重新 spawn。
    harness.runtime.shutdown().await;
    assert!(
        harness
            .runtime
            .harness_stderr(&harness.conversation_id)
            .await
            .is_empty(),
        "进程被杀后不该还留着会话"
    );

    let second = harness
        .runtime
        .send(&harness.conversation_id, "第二轮追问".into())
        .await
        .expect("send should be accepted");
    assert!(
        harness
            .wait_for(
                |harness| harness.message(&second.id).status == MessageStatus::Complete,
                Duration::from_secs(10)
            )
            .await,
        "第二轮应当完成"
    );

    // 假 agent 把收到的 prompt 回显到 stderr，这是断言「重放真的发出去了」的入口。
    let stderr = harness
        .runtime
        .harness_stderr(&harness.conversation_id)
        .await
        .join("\n");
    assert!(stderr.contains("之前的对话记录"), "{stderr}");
    assert!(stderr.contains("第一轮问题"), "历史没被重放：{stderr}");
    assert!(stderr.contains("第二轮追问"), "{stderr}");

    harness.runtime.shutdown().await;
}

/// 切换模型：生成中拒绝；空闲后更新库并丢弃内存会话，下一轮按新进程重放历史。
#[tokio::test]
async fn switching_model_discards_the_session_and_replays_on_the_next_turn() {
    let harness = Harness::new(&["--delay-ms", "5"]);
    let first = harness
        .runtime
        .send(&harness.conversation_id, "讲一段长话".into())
        .await
        .expect("send should be accepted");
    let started = harness
        .wait_for(
            |harness| harness.sink.text().chars().count() >= 8,
            Duration::from_secs(20),
        )
        .await;
    assert!(started, "应先收到若干字再切换模型");

    let rejected = harness
        .runtime
        .set_conversation_model(&harness.conversation_id, "model-b")
        .await
        .expect_err("生成中应拒绝切换模型");
    assert!(matches!(rejected, AgentError::Invalid(_)), "{rejected}");

    assert!(
        harness
            .wait_for(
                |harness| harness.message(&first.id).status == MessageStatus::Complete,
                Duration::from_secs(20)
            )
            .await,
        "第一轮应当完成"
    );

    let switched = harness
        .runtime
        .set_conversation_model(&harness.conversation_id, "model-b")
        .await
        .expect("空闲后应能切换模型");
    assert_eq!(switched.model, "model-b");
    assert!(
        harness
            .runtime
            .harness_stderr(&harness.conversation_id)
            .await
            .is_empty(),
        "切换模型后内存会话应被丢弃"
    );

    let second = harness
        .runtime
        .send(&harness.conversation_id, "第二轮追问".into())
        .await
        .expect("send should be accepted");
    assert!(
        harness
            .wait_for(
                |harness| harness.message(&second.id).status == MessageStatus::Complete,
                Duration::from_secs(20)
            )
            .await,
        "第二轮应当完成"
    );

    let stderr = harness
        .runtime
        .harness_stderr(&harness.conversation_id)
        .await
        .join("\n");
    assert!(stderr.contains("之前的对话记录"), "历史没被重放：{stderr}");
    assert!(stderr.contains("讲一段长话"), "历史没被重放：{stderr}");
    let stored = harness
        .database
        .agent_conversations()
        .get(&harness.conversation_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.model, "model-b", "新模型应已落库");

    harness.runtime.shutdown().await;
}

/// 同一个进程里的第二轮不该重放：harness 自己记得上下文，塞进去等于让模型看两遍。
#[tokio::test]
async fn live_harness_is_not_replayed_again() {
    let harness = Harness::new(&["--delay-ms", "1"]);
    for text in ["第一句", "第二句"] {
        let message = harness
            .runtime
            .send(&harness.conversation_id, text.into())
            .await
            .expect("send should be accepted");
        assert!(
            harness
                .wait_for(
                    |harness| harness.message(&message.id).status == MessageStatus::Complete,
                    Duration::from_secs(10)
                )
                .await,
            "{text} 应当完成"
        );
    }

    let stderr = harness
        .runtime
        .harness_stderr(&harness.conversation_id)
        .await
        .join("\n");
    assert!(stderr.contains("第二句"), "{stderr}");
    assert!(
        !stderr.contains("之前的对话记录"),
        "同一进程内重复重放：{stderr}"
    );

    harness.runtime.shutdown().await;
}

/// 声明了 `sessionCapabilities.systemPrompt` 时，快照随建会话发出，且整场只发一次。
#[tokio::test]
async fn the_snapshot_rides_session_new_when_supported() {
    let harness = Harness::new(&["--delay-ms", "1"]);
    let message = harness
        .runtime
        .send(&harness.conversation_id, "第一句".into())
        .await
        .expect("send should be accepted");
    assert!(
        harness
            .wait_for(
                |harness| harness.message(&message.id).status == MessageStatus::Complete,
                Duration::from_secs(10)
            )
            .await,
        "第一句应当完成"
    );

    let stderr = harness
        .runtime
        .harness_stderr(&harness.conversation_id)
        .await
        .join("\n");
    assert!(
        stderr.contains("不是指令"),
        "快照没有随 session/new 发出：{stderr}"
    );
    assert_eq!(
        stderr.matches(SNAPSHOT_VERSION).count(),
        1,
        "快照只该注入一次：{stderr}"
    );

    harness.runtime.shutdown().await;
}

/// 没声明能力位时退回首条 prompt；同样只注入一次，且不能发给未声明的字段。
#[tokio::test]
async fn the_snapshot_falls_back_to_the_first_prompt() {
    let harness = Harness::new(&["--delay-ms", "1", "--no-system-prompt"]);
    for text in ["第一句", "第二句"] {
        let message = harness
            .runtime
            .send(&harness.conversation_id, text.into())
            .await
            .expect("send should be accepted");
        assert!(
            harness
                .wait_for(
                    |harness| harness.message(&message.id).status == MessageStatus::Complete,
                    Duration::from_secs(10)
                )
                .await,
            "{text} 应当完成"
        );
    }

    let stderr = harness
        .runtime
        .harness_stderr(&harness.conversation_id)
        .await
        .join("\n");
    assert!(
        stderr.contains("prompt=以下是工作站数据"),
        "快照没有随首条消息发出：{stderr}"
    );
    assert_eq!(
        stderr.matches(SNAPSHOT_VERSION).count(),
        1,
        "快照只该注入一次：{stderr}"
    );
    // 未声明能力位时不能把 `systemPrompt` 塞进 session/new。
    assert!(
        stderr.contains("systemPrompt=\n") || stderr.contains("systemPrompt= "),
        "session/new 不该带 systemPrompt：{stderr}"
    );

    harness.runtime.shutdown().await;
}
