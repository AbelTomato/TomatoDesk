//! 会话生命周期：建会话 → 握手 → 发送 → 收事件 → 收尾。
//!
//! 这一层是 M1 的核心：它把 ACP 的 `session/update` 翻译成归一化事件、把每轮内容
//! 落到库里、把崩溃与取消收敛成三种终态。M2 换 harness 时这里不应该改。

use std::{
    collections::HashMap,
    fmt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde_json::{Value, json};
use tokio::sync::{Mutex, Notify, mpsc, watch};

use crate::{
    domain::agent::{
        AgentEvent, Conversation, ConversationSummary, DataScopes, McpInjection, Message,
        MessagePartKind, MessageRole, MessageStatus, NewConversation, NewMessage, PlanEntry,
        ProbeStatus, Provider, ProviderEndpoint, ProviderKind,
    },
    infrastructure::{
        agent::acp::{
            self, AcpClient, AcpError, AcpProcess, CANCEL_GRACE, SessionUpdate, SessionUpdateParams,
        },
        db::{Database, DbError},
    },
};

use super::stream::StreamHub;

/// M1 的默认 harness 标识。M2 会换成真实描述符，这个 id 只影响历史会话的归属。
pub const DEFAULT_PROVIDER_ID: &str = "fake";

/// 消息窗口：长会话只渲染最近 80 条，向上滚动再按需加载。
pub const MESSAGE_WINDOW: u32 = 80;

/// 重放的轮数（规范 §3.1 坑 2 / D15）。
///
/// `loadSession` 是 false：harness 每换一个进程就失忆，而 Desk 的 transcript 才是
/// 权威。重开会话时把最近几轮拼进首条 prompt，是「多轮」能成立的前提。
const REPLAY_TURNS: usize = 6;
/// 重放的总字符预算。撑爆首轮 prompt 比失忆更糟，超了从最早一轮开始丢。
const REPLAY_BUDGET_CHARS: usize = 6_000;
/// 单条消息的字符上限：一条超长消息不该把其余几轮全挤出去。
const REPLAY_ITEM_CHARS: usize = 1_500;

/// 一轮对话的两个「静默预算」（契约 §5）。
///
/// 不是整轮上限——一轮该跑多久由模型和工具决定，卡死定时器会把长任务误杀。
/// 卡住的是**没有任何 `session/update`** 的那段时间：真实 harness 挂在工具调用上时
/// 就是这种表现，界面上只剩一个转圈，用户除了取消没有别的办法。
#[derive(Debug, Clone, Copy)]
pub struct TurnTimeouts {
    /// 发出 `session/prompt` 后等第一个分片的上限。冷启动要建连接、跑系统提示，给宽一点。
    pub first_chunk: Duration,
    /// 两个分片之间的上限。工具调用可能很久没有正文，但 `tool_call_update` 也算进度。
    pub idle: Duration,
}

impl Default for TurnTimeouts {
    fn default() -> Self {
        Self {
            first_chunk: Duration::from_secs(45),
            idle: Duration::from_secs(90),
        }
    }
}

/// 静默超时的两种情形。文案不同：一个是「模型没开始」，一个是「模型卡住了」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stalled {
    FirstChunk,
    Idle,
}

#[derive(Debug)]
pub enum AgentError {
    Database(DbError),
    Acp(AcpError),
    NotFound(&'static str),
    /// 入参问题：空消息、harness 被禁用等，用户能自己修。
    Invalid(String),
}

impl AgentError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Database(_) => "database_error",
            Self::Acp(error) => error.code(),
            Self::NotFound(_) => "not_found",
            Self::Invalid(_) => "invalid_request",
        }
    }
}

impl fmt::Display for AgentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(error) => write!(formatter, "数据库操作失败：{error}"),
            Self::Acp(error) => write!(formatter, "{error}"),
            Self::NotFound(entity) => write!(formatter, "{entity} 不存在"),
            Self::Invalid(message) => write!(formatter, "{message}"),
        }
    }
}

impl std::error::Error for AgentError {}

impl From<DbError> for AgentError {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

impl From<AcpError> for AgentError {
    fn from(error: AcpError) -> Self {
        Self::Acp(error)
    }
}

/// 一轮对话的累积状态。事件泵按 `message_id` 把增量写到这里，
/// 收尾时一次性落库——按 token 写库会把磁盘打满。
struct ActiveTurn {
    message_id: String,
    text: String,
    reasoning: String,
}

struct AgentSession {
    conversation_id: String,
    session_id: String,
    client: Arc<AcpClient>,
    process: Arc<AcpProcess>,
    turn: Mutex<Option<ActiveTurn>>,
    turn_finished: Notify,
    /// 每收到一个 `session/update` 就加一。看门狗靠它判断「还在动」——
    /// 用 `watch` 而不是 `Notify`，因为 `Notify` 会丢掉「在注册之前就发生」的通知。
    progress: watch::Sender<u64>,
    /// 用户按过取消。取消超时强杀进程时，据此把终态判成「已停止」而不是「失败」。
    cancel_requested: AtomicBool,
    /// 这个 harness 进程还没收到过任何 prompt：首条 prompt 要补上历史。
    ///
    /// 进程活着时不需要重放（上下文就在 harness 里），进程没了才需要。
    /// 用 `swap` 而不是读后写，避免并发发送时重放两次。
    replay_pending: AtomicBool,
    /// 工作站快照还没送出去：`session/new` 不支持 `systemPrompt` 时，随首条 prompt 前置。
    ///
    /// 与 `replay_pending` 分开记：重放被消费掉不等于快照已发送（反之亦然）。
    snapshot_pending: AtomicBool,
}

/// Agent 运行时：所有会话共享一个数据库、一个事件出口。
pub struct AgentRuntime {
    database: Database,
    hub: StreamHub,
    sessions: Mutex<HashMap<String, Arc<AgentSession>>>,
    /// 沙箱根目录；每个 harness 一个子目录，绝不指向仓库。
    sandbox_root: PathBuf,
    /// 数据面要读的数据库文件。`None` 表示不注入 MCP（集成测试与旧路径）。
    mcp_database: Option<PathBuf>,
    turn_timeouts: TurnTimeouts,
    client_version: &'static str,
}

impl AgentRuntime {
    pub fn new(database: Database, hub: StreamHub, sandbox_root: PathBuf) -> Self {
        Self {
            database,
            hub,
            sessions: Mutex::new(HashMap::new()),
            sandbox_root,
            mcp_database: None,
            turn_timeouts: TurnTimeouts::default(),
            client_version: env!("CARGO_PKG_VERSION"),
        }
    }

    /// 覆盖静默预算。集成测试用毫秒级的值跑「卡住」的两条路径，不必真等 45 秒。
    pub fn with_turn_timeouts(mut self, timeouts: TurnTimeouts) -> Self {
        self.turn_timeouts = timeouts;
        self
    }

    /// 打开数据面：`session/new` 会带上 MCP server，Agent 因此能读工作站数据。
    ///
    /// 不注入时（测试、或将来 `agent.enabled=false`）Agent 只能聊天，
    /// 这与「没有写操作」一样是可接受的降级。
    pub fn with_mcp_database(mut self, path: impl Into<PathBuf>) -> Self {
        self.mcp_database = Some(path.into());
        self
    }

    /// 启动时把残留的 `streaming` 改成 `interrupted`。
    pub fn recover_interrupted(&self) -> Result<usize, AgentError> {
        Ok(self.database.agent_messages().interrupt_streaming()?)
    }

    /// 写入 M1 的默认 harness 描述符。
    ///
    /// 每次启动都 upsert：调试构建的可执行文件位置会变，命令要跟着刷新；
    /// 探测结果不受影响（upsert 不碰 `probe_status`）。
    pub fn seed_default_provider(&self) -> Result<(), AgentError> {
        let command = acp::resolve_fixture_agent()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "fake-acp-agent".to_owned());
        let provider = Provider {
            id: DEFAULT_PROVIDER_ID.to_owned(),
            kind: ProviderKind::Acp,
            label: "假 Agent（M1）".to_owned(),
            command,
            args: Vec::new(),
            cwd: self
                .sandbox_for(DEFAULT_PROVIDER_ID)
                .to_string_lossy()
                .into_owned(),
            endpoint: ProviderEndpoint::Chat,
            mcp_injection: McpInjection::Acp,
            readonly: true,
            enabled: true,
            probe_status: ProbeStatus::Unknown,
            last_error: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        self.database.agent_providers().upsert(&provider)?;
        Ok(())
    }

    pub fn list_conversations(&self, limit: u32) -> Result<Vec<ConversationSummary>, AgentError> {
        Ok(self.database.agent_conversations().list(limit)?)
    }

    /// 设置页用的 harness 列表：不拉起进程，只读描述符。
    pub fn providers(&self) -> Result<Vec<Provider>, AgentError> {
        Ok(self.database.agent_providers().list()?)
    }

    /// 数据域开关：MCP 子进程每次 `tools/list` / `tools/call` 都会重新读一次。
    pub fn data_scopes(&self) -> Result<DataScopes, AgentError> {
        super::settings::data_scopes(&self.database)
    }

    pub fn save_data_scopes(&self, scopes: DataScopes) -> Result<DataScopes, AgentError> {
        super::settings::save_data_scopes(&self.database, scopes)
    }

    /// 新建会话。`provider_id` 为空时自动挑一个可用的 harness。
    ///
    /// M1 写死 `fake`：那时只有一个描述符，写死不影响任何人。接真实 harness 后必须
    /// 能选后端——否则切换 harness 只能靠改库，而且旧会话会全部指向一个不存在的程序。
    pub fn create_conversation(
        &self,
        provider_id: Option<&str>,
        model: Option<String>,
    ) -> Result<Conversation, AgentError> {
        let provider = self.resolve_provider(provider_id)?;
        if !provider.enabled {
            return Err(AgentError::Invalid("harness 已被禁用".into()));
        }
        Ok(self
            .database
            .agent_conversations()
            .create(NewConversation {
                provider_id: provider.id,
                model: model.unwrap_or_default(),
                title: "新对话".into(),
            })?)
    }

    /// 挑 harness：指定了就用指定的；没指定交给 `pick_default_provider`。
    fn resolve_provider(&self, provider_id: Option<&str>) -> Result<Provider, AgentError> {
        if let Some(id) = provider_id {
            let id = id.trim();
            return self
                .database
                .agent_providers()
                .get(id)?
                .ok_or(AgentError::NotFound("agent provider"));
        }

        let providers = self.database.agent_providers().list()?;
        pick_default_provider(&providers)
            .cloned()
            .ok_or(AgentError::NotFound("agent provider"))
    }

    pub fn messages(&self, conversation_id: &str, limit: u32) -> Result<Vec<Message>, AgentError> {
        if self
            .database
            .agent_conversations()
            .get(conversation_id)?
            .is_none()
        {
            return Err(AgentError::NotFound("agent conversation"));
        }
        Ok(self
            .database
            .agent_messages()
            .recent(conversation_id, limit)?)
    }

    /// 发一条消息：落两条消息（用户 + 正在生成的 assistant），立刻返回 assistant 的 id。
    ///
    /// 握手放在后台任务里：第一次连接可能要几秒，命令层不该卡住；
    /// 失败会以 `turn.failed` 事件回来，界面上那条消息变成「失败可重试」。
    pub async fn send(
        self: &Arc<Self>,
        conversation_id: &str,
        text: String,
    ) -> Result<Message, AgentError> {
        let text = text.trim().to_owned();
        if text.is_empty() {
            return Err(AgentError::Invalid("消息不能为空".into()));
        }
        self.database
            .agent_conversations()
            .get(conversation_id)?
            .ok_or(AgentError::NotFound("agent conversation"))?;

        // 先把历史取出来，再写这条用户消息：否则重放里会包含「当前这句」，
        // 模型会看到自己刚被问过一遍。
        let history = self
            .database
            .agent_messages()
            .recent(conversation_id, (REPLAY_TURNS * 2) as u32)?;

        self.database.agent_messages().create(NewMessage {
            conversation_id: conversation_id.to_owned(),
            role: MessageRole::User,
            content: text.clone(),
            status: MessageStatus::Complete,
        })?;
        self.database
            .agent_conversations()
            .adopt_title_from_first_message(conversation_id, &text)?;

        let assistant = self.database.agent_messages().create(NewMessage {
            conversation_id: conversation_id.to_owned(),
            role: MessageRole::Assistant,
            content: String::new(),
            status: MessageStatus::Streaming,
        })?;

        let runtime = Arc::clone(self);
        let conversation_id = conversation_id.to_owned();
        let message_id = assistant.id.clone();
        // 命令层已经跑在 Tauri 的 tokio runtime 上，这里直接 spawn；
        // 用 `tokio::spawn` 而不是 `tauri::async_runtime::spawn` 是为了让集成测试能驱动它。
        tokio::spawn(async move {
            runtime
                .run_turn(conversation_id, message_id, text, history)
                .await;
        });

        Ok(assistant)
    }

    /// 取消：两段式。先发通知等 `cancelled`，超时才杀进程。
    pub async fn cancel(&self, conversation_id: &str) -> Result<(), AgentError> {
        let session = {
            let sessions = self.sessions.lock().await;
            sessions.get(conversation_id).cloned()
        };
        let Some(session) = session else {
            return Ok(());
        };
        if session.turn.lock().await.is_none() {
            // 空闲时取消是无害的 no-op，契约也这么要求。
            return Ok(());
        }

        session.cancel_requested.store(true, Ordering::SeqCst);
        // 先注册再发通知，避免「收尾比注册更快」导致白等 3 秒。
        let notified = session.turn_finished.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        acp::cancel(&session.client, &session.session_id)?;
        match tokio::time::timeout(CANCEL_GRACE, notified).await {
            Ok(()) => Ok(()),
            Err(_) => {
                // 对端不配合：关管道、杀进程，终态由 run_turn 收成「已停止」。
                session.process.kill();
                Err(AgentError::Acp(AcpError::Timeout("session/cancel")))
            }
        }
    }

    /// 探测所有描述符：能起进程并握手成功才算 `ok`。
    pub async fn probe(&self) -> Result<Vec<Provider>, AgentError> {
        let providers = self.database.agent_providers().list()?;
        for provider in &providers {
            let (status, error) = self.probe_one(provider).await;
            self.database
                .agent_providers()
                .set_probe(&provider.id, status, error.as_deref())?;
        }
        Ok(self.database.agent_providers().list()?)
    }

    async fn probe_one(&self, provider: &Provider) -> (ProbeStatus, Option<String>) {
        if !executable_exists(&provider.command) {
            return (
                ProbeStatus::Missing,
                Some(format!("未找到可执行文件：{}", provider.command)),
            );
        }
        let sandbox = self.sandbox_for(&provider.id);
        match acp::spawn(&provider.command, &provider.args, &sandbox).await {
            Ok(spawned) => {
                let client = spawned.process.client();
                let result = acp::initialize(&client, self.client_version).await;
                spawned.process.kill();
                match result {
                    Ok(_) => (ProbeStatus::Ok, None),
                    Err(error) => (ProbeStatus::Failed, Some(error.to_string())),
                }
            }
            Err(error) => (ProbeStatus::Failed, Some(error.to_string())),
        }
    }

    /// 当前会话 harness 的 stderr 尾部。只在 fixtures 下给集成测试断言用：
    /// 假 agent 会把收到的 prompt 回显到 stderr，这是验证「重放真的发出去了」的唯一入口。
    #[cfg(any(test, feature = "fixtures"))]
    pub async fn harness_stderr(&self, conversation_id: &str) -> Vec<String> {
        let sessions = self.sessions.lock().await;
        sessions
            .get(conversation_id)
            .map(|session| session.process.stderr_tail())
            .unwrap_or_default()
    }

    /// 停掉所有会话进程。集成测试收尾时调用，避免留下假 agent 进程。
    pub async fn shutdown(&self) {
        let sessions = {
            let mut sessions = self.sessions.lock().await;
            sessions
                .drain()
                .map(|(_, session)| session)
                .collect::<Vec<_>>()
        };
        for session in sessions {
            session.process.kill();
        }
    }

    fn sandbox_for(&self, provider_id: &str) -> PathBuf {
        self.sandbox_root.join(provider_id)
    }

    /// `session/new` 的 `mcpServers`。stdio 单一路径（规范 §6.1 / D18）。
    ///
    /// 没有数据库路径或取不到自身可执行文件时返回空：宁可不给工具，
    /// 也不给一个必然启动失败的入口——后者会让 `session/new` 直接超时。
    fn mcp_servers(&self) -> Vec<Value> {
        let Some(database) = self.mcp_database.as_deref() else {
            return Vec::new();
        };
        let Ok(executable) = std::env::current_exe() else {
            return Vec::new();
        };
        vec![mcp_server_entry(&executable, database)]
    }

    async fn ensure_session(
        self: &Arc<Self>,
        conversation_id: &str,
    ) -> Result<Arc<AgentSession>, AgentError> {
        let mut sessions = self.sessions.lock().await;
        if let Some(session) = sessions.get(conversation_id) {
            if session.process.is_running() {
                return Ok(session.clone());
            }
            sessions.remove(conversation_id);
        }

        let conversation = self
            .database
            .agent_conversations()
            .get(conversation_id)?
            .ok_or(AgentError::NotFound("agent conversation"))?;
        let provider = self
            .database
            .agent_providers()
            .get(&conversation.provider_id)?
            .ok_or(AgentError::NotFound("agent provider"))?;
        if !provider.enabled {
            return Err(AgentError::Invalid("harness 已被禁用".into()));
        }
        if provider.kind != ProviderKind::Acp {
            return Err(AgentError::Invalid(
                "v1.0.0 只实现 acp 描述符，cli_stdout 留作降级兜底".into(),
            ));
        }

        let sandbox = self.sandbox_for(&provider.id);
        let spawned = acp::spawn(&provider.command, &provider.args, &sandbox).await?;
        let client = spawned.process.client();

        let info = match acp::initialize(&client, self.client_version).await {
            Ok(info) => info,
            Err(error) => {
                spawned.process.kill();
                self.record_probe(&provider.id, ProbeStatus::Failed, Some(&error));
                return Err(error.into());
            }
        };
        // 快照走「能力位优先」：harness 声明了 sessionCapabilities.systemPrompt 就随
        // `session/new` 发 append；没声明就只能等你第一条 prompt——ACP v1 不允许发送
        // 未声明的字段，硬发会被当成 schema 违规。
        let system_prompt = if info.supports_system_prompt() {
            self.snapshot_text().map(|text| {
                json!({
                    "mode": "append",
                    "content": [{ "type": "text", "text": text }],
                })
            })
        } else {
            None
        };
        let snapshot_delivered = system_prompt.is_some();

        let session_id = match acp::new_session(
            &client,
            &sandbox.to_string_lossy(),
            self.mcp_servers(),
            system_prompt,
        )
        .await
        {
            Ok(session_id) => session_id,
            Err(error) => {
                spawned.process.kill();
                self.record_probe(&provider.id, ProbeStatus::Failed, Some(&error));
                return Err(error.into());
            }
        };

        let _ = self
            .database
            .agent_conversations()
            .set_session_id(conversation_id, Some(&session_id));
        let _ = self
            .database
            .agent_providers()
            .set_probe(&provider.id, ProbeStatus::Ok, None);

        let (progress, _) = watch::channel(0_u64);
        let session = Arc::new(AgentSession {
            conversation_id: conversation_id.to_owned(),
            session_id: session_id.clone(),
            client,
            process: Arc::new(spawned.process),
            turn: Mutex::new(None),
            turn_finished: Notify::new(),
            progress,
            cancel_requested: AtomicBool::new(false),
            replay_pending: AtomicBool::new(true),
            snapshot_pending: AtomicBool::new(!snapshot_delivered),
        });
        sessions.insert(conversation_id.to_owned(), session.clone());
        // 先把 session 放进表再起事件泵：泵退出时会回头删表项。
        drop(sessions);

        self.hub.send(AgentEvent::SessionReady {
            conversation_id: conversation_id.to_owned(),
            session_id,
            agent_name: info.agent_name(),
        });
        self.start_pump(session.clone(), spawned.notifications);
        Ok(session)
    }

    /// 组装工作站快照文本；组装失败或结果为空时返回 `None`。
    ///
    /// 失败不阻断会话：少一段上下文可以接受，一次查询失败就建不成会话不行。
    fn snapshot_text(&self) -> Option<String> {
        let scopes = self.data_scopes().unwrap_or_else(|error| {
            eprintln!("[tomatodesk] 读取数据域开关失败，快照按全开处理：{error}");
            DataScopes::default()
        });
        match super::context::build(&self.database, &scopes) {
            Ok(snapshot) if !snapshot.is_empty() => Some(snapshot),
            Ok(_) => None,
            Err(error) => {
                eprintln!("[tomatodesk] 组装工作站快照失败：{error}");
                None
            }
        }
    }

    fn record_probe(&self, provider_id: &str, status: ProbeStatus, error: Option<&AcpError>) {
        let message = error.map(ToString::to_string);
        let _ = self
            .database
            .agent_providers()
            .set_probe(provider_id, status, message.as_deref());
    }

    /// 事件泵：把 `session/update` 翻成归一化事件，并累积本轮正文。
    fn start_pump(
        self: &Arc<Self>,
        session: Arc<AgentSession>,
        mut notifications: mpsc::UnboundedReceiver<SessionUpdateParams>,
    ) {
        let runtime = Arc::clone(self);
        tokio::spawn(async move {
            while let Some(params) = notifications.recv().await {
                runtime.handle_update(&session, params).await;
            }
            runtime.hub.send(AgentEvent::SessionClosed {
                conversation_id: session.conversation_id.clone(),
                reason: "harness_exited".into(),
            });
            // 只删自己。旧进程退出可能晚于新会话建立（重启、崩溃后立刻重发），
            // 按 id 无条件删会把刚建好的会话一起清掉，下一轮又得重新握手——
            // 表现为「每发一条都要冷启动一次」。
            let mut sessions = runtime.sessions.lock().await;
            if sessions
                .get(&session.conversation_id)
                .is_some_and(|current| Arc::ptr_eq(current, &session))
            {
                sessions.remove(&session.conversation_id);
            }
        });
    }

    async fn handle_update(&self, session: &Arc<AgentSession>, params: SessionUpdateParams) {
        // 任何一帧都算「还活着」：正文、思考、工具调用、计划更新都说明 harness 在干活。
        // 放在所有提前 return 之前，否则工具调用类的更新会被漏算。
        session.progress.send_modify(|seq| *seq += 1);

        if let Some((kind, text)) = params.update.text_delta() {
            let message_id = {
                let mut turn = session.turn.lock().await;
                let Some(active) = turn.as_mut() else {
                    // 本轮已经收尾，晚到的分片丢弃：写进去只会污染下一条消息。
                    return;
                };
                if kind == "text" {
                    active.text.push_str(&text);
                } else {
                    active.reasoning.push_str(&text);
                }
                active.message_id.clone()
            };
            let conversation_id = session.conversation_id.clone();
            let event = if kind == "text" {
                AgentEvent::TextDelta {
                    conversation_id,
                    message_id,
                    text,
                }
            } else {
                AgentEvent::ReasoningDelta {
                    conversation_id,
                    message_id,
                    text,
                }
            };
            self.hub.send(event);
            return;
        }

        match params.update {
            SessionUpdate::ToolCall {
                tool_call_id,
                title,
                kind,
                status,
            } => {
                let Some(message_id) = self.active_message_id(session).await else {
                    return;
                };
                let tool_call_id = tool_call_id.unwrap_or_default();
                let status = status.unwrap_or_else(|| "in_progress".to_owned());
                // 用引用写 JSON：后面还要把 title / kind / status 放进事件，别提前移走。
                let payload = json!({
                    "toolCallId": &tool_call_id,
                    "title": &title,
                    "kind": &kind,
                    "status": &status,
                });
                let _ = self.database.agent_messages().append_part(
                    &message_id,
                    MessagePartKind::ToolCall,
                    &payload.to_string(),
                );
                self.hub.send(AgentEvent::ToolCall {
                    conversation_id: session.conversation_id.clone(),
                    message_id,
                    tool_call_id,
                    title: title.unwrap_or_else(|| "工具调用".to_owned()),
                    status,
                    kind,
                });
            }
            SessionUpdate::ToolCallUpdate {
                tool_call_id,
                status,
                content,
                ..
            } => {
                let Some(message_id) = self.active_message_id(session).await else {
                    return;
                };
                let tool_call_id = tool_call_id.unwrap_or_default();
                let status = status.unwrap_or_else(|| "completed".to_owned());
                let payload = json!({
                    "toolCallId": &tool_call_id,
                    "status": &status,
                    "content": &content,
                });
                let _ = self.database.agent_messages().append_part(
                    &message_id,
                    MessagePartKind::ToolResult,
                    &payload.to_string(),
                );
                self.hub.send(AgentEvent::ToolResult {
                    conversation_id: session.conversation_id.clone(),
                    message_id,
                    tool_call_id,
                    status,
                    content: content.map(|value| value.to_string()),
                });
            }
            SessionUpdate::Plan { entries } => {
                let Some(message_id) = self.active_message_id(session).await else {
                    return;
                };
                self.hub.send(AgentEvent::PlanUpdate {
                    conversation_id: session.conversation_id.clone(),
                    message_id,
                    entries: entries
                        .into_iter()
                        .map(|entry| PlanEntry {
                            content: entry.content,
                            status: entry.status,
                        })
                        .collect(),
                });
            }
            _ => {}
        }
    }

    async fn active_message_id(&self, session: &Arc<AgentSession>) -> Option<String> {
        session
            .turn
            .lock()
            .await
            .as_ref()
            .map(|turn| turn.message_id.clone())
    }

    /// 跑一轮：握手 → 发送 → 收尾。所有失败都在这里收敛成消息终态。
    ///
    /// `history` 是本条消息之前的内容，只在「刚起的 harness 进程」上使用：
    /// 进程活着时上下文在 harness 那边，再塞一遍等于让模型看两遍同一段对话。
    async fn run_turn(
        self: Arc<Self>,
        conversation_id: String,
        message_id: String,
        text: String,
        history: Vec<Message>,
    ) {
        let session = match self.ensure_session(&conversation_id).await {
            Ok(session) => session,
            Err(error) => {
                self.fail_turn(&conversation_id, &message_id, &error);
                return;
            }
        };

        session.cancel_requested.store(false, Ordering::SeqCst);
        {
            let mut turn = session.turn.lock().await;
            *turn = Some(ActiveTurn {
                message_id: message_id.clone(),
                text: String::new(),
                reasoning: String::new(),
            });
        }

        // 新进程的第一条 prompt 带上历史。只在真正发出去之前消费这个标记：
        // 握手失败时进程会重建，下一次发送还能拿到重放。
        let mut prompt_text = if session.replay_pending.swap(false, Ordering::SeqCst) {
            replay_prompt(&history, &text)
        } else {
            text
        };

        // harness 不支持 `session/new.systemPrompt` 时，快照走首条 prompt。
        // 顺序是「快照 → 历史 → 当前问题」：先给背景，再给对话，最后给这一问。
        if session.snapshot_pending.swap(false, Ordering::SeqCst)
            && let Some(snapshot) = self.snapshot_text()
        {
            prompt_text = format!("{snapshot}\n\n{prompt_text}");
        }

        let mut progress = session.progress.subscribe();
        let prompt = acp::prompt(&session.client, &session.session_id, prompt_text);
        tokio::pin!(prompt);
        let (result, stalled) = tokio::select! {
            result = &mut prompt => (result, None),
            stalled = watch_stall(&mut progress, self.turn_timeouts) => {
                // 超时先发 cancel 而不是杀进程：harness 可能只是慢，杀进程会连带丢掉
                // 已经跑了一半的工具调用。对端不配合时进程留着，用户重试或下次探测收尾。
                let _ = acp::cancel(&session.client, &session.session_id);
                (Err(AcpError::Timeout("session/prompt")), Some(stalled))
            }
        };
        // 先取走累积内容再落库：之后到的分片会被丢弃，不会串到下一轮。
        let active = session.turn.lock().await.take();
        let content = active.map(|turn| turn.text).unwrap_or_default();
        let cancelled = session.cancel_requested.load(Ordering::SeqCst);

        match result {
            Ok(stop_reason) => {
                let status = if stop_reason == "cancelled" {
                    MessageStatus::Interrupted
                } else {
                    MessageStatus::Complete
                };
                let _ = self.database.agent_messages().finalize(
                    &message_id,
                    status,
                    &content,
                    Some(&stop_reason),
                    None,
                );
                self.hub.send(AgentEvent::TurnCompleted {
                    conversation_id,
                    message_id,
                    stop_reason,
                });
            }
            Err(error) => {
                // 用户取消后强杀进程会得到 `Exited`：这是「已停止」，不是「失败」。
                let (status, code, reason) = match (&error, cancelled) {
                    (AcpError::Cancelled, _) => (
                        MessageStatus::Interrupted,
                        "cancelled",
                        "cancelled".to_owned(),
                    ),
                    (_, true) => (
                        MessageStatus::Interrupted,
                        "cancelled",
                        "cancelled".to_owned(),
                    ),
                    (_, false) => (MessageStatus::Failed, error.code(), String::new()),
                };
                let _ = self.database.agent_messages().finalize(
                    &message_id,
                    status,
                    &content,
                    if reason.is_empty() {
                        None
                    } else {
                        Some(&reason)
                    },
                    if status == MessageStatus::Failed {
                        Some(code)
                    } else {
                        None
                    },
                );
                if status == MessageStatus::Failed {
                    self.hub.send(AgentEvent::TurnFailed {
                        conversation_id,
                        message_id,
                        error_code: code.to_owned(),
                        message: stall_message(stalled, self.turn_timeouts)
                            .unwrap_or_else(|| error.to_string()),
                    });
                } else {
                    self.hub.send(AgentEvent::TurnCompleted {
                        conversation_id,
                        message_id,
                        stop_reason: "cancelled".to_owned(),
                    });
                }
            }
        }

        session.turn_finished.notify_waiters();
    }

    fn fail_turn(&self, conversation_id: &str, message_id: &str, error: &AgentError) {
        let code = error.code();
        let _ = self.database.agent_messages().finalize(
            message_id,
            MessageStatus::Failed,
            "",
            None,
            Some(code),
        );
        self.hub.send(AgentEvent::TurnFailed {
            conversation_id: conversation_id.to_owned(),
            message_id: message_id.to_owned(),
            error_code: code.to_owned(),
            message: error.to_string(),
        });
    }
}

/// 把上一段的对话拼到当前消息前面。
///
/// 没有可重放的内容时原样返回：新会话不该被塞一段空模板，那只会浪费首轮的 token。
fn replay_prompt(history: &[Message], current: &str) -> String {
    match replay_prefix(history) {
        Some(prefix) => format!("{prefix}\n\n[当前消息]\n{current}"),
        None => current.to_owned(),
    }
}

/// 重放块：最近 `REPLAY_TURNS` 轮里已完成（或被用户中断）的正文，按时间正序。
///
/// 三条取舍写在实现里，免得以后被当成「顺手简化」删掉：
/// - 只重放正文，不重放工具调用。工具结果可能很大，且模型能从数据面重新查。
/// - 只重放 `Complete` / `Interrupted`。失败与仍在流式中的消息没有可信内容。
/// - 超预算从**最早**一轮开始丢：近处的那一轮才是下一句真正依赖的上下文。
fn replay_prefix(history: &[Message]) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut budget = REPLAY_BUDGET_CHARS;
    for message in history.iter().rev() {
        if lines.len() >= REPLAY_TURNS * 2 {
            break;
        }
        if !matches!(
            message.status,
            MessageStatus::Complete | MessageStatus::Interrupted
        ) {
            continue;
        }
        let content = message.content.trim();
        if content.is_empty() {
            continue;
        }
        let speaker = match message.role {
            MessageRole::User => "用户",
            MessageRole::Assistant => "助手",
        };
        let line = format!("{speaker}：{}", clip(content, REPLAY_ITEM_CHARS));
        let cost = line.chars().count();
        if cost > budget {
            break;
        }
        budget -= cost;
        lines.push(line);
    }

    if lines.is_empty() {
        return None;
    }
    lines.reverse();
    Some(format!(
        "以下是你在这条会话里之前的对话记录（工作站留存，可能已截断）。\
         把它当作上下文继续回答，不要复述这段记录。\n\n{}",
        lines.join("\n")
    ))
}

/// 按字符数裁剪。用 `chars` 而不是字节：中文按字节切会切出半个字。
fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

/// 没指定 harness 时的挑选顺序：探测通过的优先，其次任意启用的。
/// 「优先探测通过」不是锦上添花：描述符里可能躺着装了一半的 harness，
/// 随手挑中它，新建的会话第一条消息就失败，而用户只是点了「新对话」。
fn pick_default_provider(providers: &[Provider]) -> Option<&Provider> {
    providers
        .iter()
        .find(|provider| provider.enabled && provider.probe_status == ProbeStatus::Ok)
        .or_else(|| providers.iter().find(|provider| provider.enabled))
}

/// 等下一个分片，等到就重置预算。与 `session/prompt` 赛跑，谁先结束谁说了算。
///
/// 用 `watch` 的「版本号变了」而不是定时轮询：分片可能几十毫秒一个，
/// 轮询要么太密（空转）要么太疏（误判卡住）。
async fn watch_stall(progress: &mut watch::Receiver<u64>, timeouts: TurnTimeouts) -> Stalled {
    let mut seen = false;
    let mut deadline = tokio::time::Instant::now() + timeouts.first_chunk;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                return if seen { Stalled::Idle } else { Stalled::FirstChunk };
            }
            changed = progress.changed() => {
                match changed {
                    Ok(()) => {
                        seen = true;
                        deadline = tokio::time::Instant::now() + timeouts.idle;
                    }
                    // 发送端随会话一起销毁，说明本轮已经收尾。把超时推到很远的将来，
                    // 让外层只等 prompt 自己的结果，而不是立刻报一个假的「卡住」。
                    Err(_) => deadline = tokio::time::Instant::now() + Duration::from_secs(86_400),
                }
            }
        }
    }
}

/// 静默超时的用户文案。与「已取消」必须能区分：一个是模型的问题，一个是用户的选择。
fn stall_message(stalled: Option<Stalled>, timeouts: TurnTimeouts) -> Option<String> {
    match stalled? {
        Stalled::FirstChunk => Some(format!(
            "模型在 {}内没有开始响应，已停止等待",
            describe_budget(timeouts.first_chunk)
        )),
        Stalled::Idle => Some(format!(
            "模型超过 {}没有新输出，已停止等待",
            describe_budget(timeouts.idle)
        )),
    }
}

/// 预算的人话写法：45 秒 / 300 毫秒。测试用毫秒级预算，`as_secs()` 会印出「0 秒」。
fn describe_budget(budget: Duration) -> String {
    if budget.as_secs() >= 1 {
        format!("{} 秒", budget.as_secs())
    } else {
        format!("{} 毫秒", budget.as_millis())
    }
}

/// 构造 `session/new` 里的一条 MCP server 描述。
///
/// 三条都按 ACP 的 stdio 形状写：`command` 必须是绝对路径（harness 的 cwd 是空沙箱，
/// 相对路径找不到），`env` 只带数据库路径——密钥与令牌与数据面无关。
fn mcp_server_entry(executable: &Path, database: &Path) -> Value {
    json!({
        "name": "tomatodesk",
        "command": executable.to_string_lossy(),
        "args": ["--mcp-stdio"],
        "env": { "TOMATODESK_DB_PATH": database.to_string_lossy() },
    })
}

/// 命令是否可能被找到：绝对路径看文件，裸命令名扫 PATH。
///
/// 这里只做「能不能找到」的粗判，真正的可用性靠 spawn + 握手验证。
fn executable_exists(command: &str) -> bool {
    let path = Path::new(command);
    if path.is_absolute() || command.contains('/') || command.contains('\\') {
        return path.exists();
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|directory| {
        if directory.join(command).exists() {
            return true;
        }
        #[cfg(windows)]
        {
            ["exe", "cmd", "bat"]
                .iter()
                .any(|extension| directory.join(format!("{command}.{extension}")).exists())
        }
        #[cfg(not(windows))]
        {
            false
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_path_probe_checks_the_file() {
        assert!(!executable_exists(
            "C:/definitely/not/here/fake-acp-agent.exe"
        ));
    }

    #[test]
    fn bare_command_probe_scans_path() {
        // `cargo` 一定在 PATH 上（测试就是它跑起来的），用一个不存在的名字做反例。
        assert!(executable_exists("cargo"));
        assert!(!executable_exists("tomatodesk-nonexistent-binary"));
    }

    /// 数据面注入的形状是 F4 冻结物：字段名写错，harness 就静默拿不到工具。
    #[test]
    fn mcp_entry_uses_stdio_shape() {
        let entry = mcp_server_entry(
            Path::new("C:/Apps/TomatoDesk/tomatodesk.exe"),
            Path::new("C:/Data/tomatodesk.sqlite3"),
        );
        assert_eq!(entry["name"], "tomatodesk");
        assert_eq!(entry["command"], "C:/Apps/TomatoDesk/tomatodesk.exe");
        assert_eq!(entry["args"][0], "--mcp-stdio");
        assert_eq!(
            entry["env"]["TOMATODESK_DB_PATH"],
            "C:/Data/tomatodesk.sqlite3"
        );
        // 不能带 HTTP 形状的字段：两种形状混写会让 harness 解析失败。
        assert!(entry.get("type").is_none());
        assert!(entry.get("url").is_none());
    }

    fn provider(id: &str, enabled: bool, probe_status: ProbeStatus) -> Provider {
        Provider {
            id: id.to_owned(),
            kind: ProviderKind::Acp,
            label: id.to_owned(),
            command: "harness".to_owned(),
            args: Vec::new(),
            cwd: String::new(),
            endpoint: ProviderEndpoint::Chat,
            mcp_injection: McpInjection::Acp,
            readonly: true,
            enabled,
            probe_status,
            last_error: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn default_provider_prefers_a_probed_one() {
        // 排在前面的那个没探测过（可能根本没装），不能因为它靠前就选中它。
        let providers = [
            provider("opencode", true, ProbeStatus::Unknown),
            provider("codex", true, ProbeStatus::Ok),
        ];
        assert_eq!(
            pick_default_provider(&providers).map(|p| &p.id),
            Some(&"codex".to_owned())
        );
    }

    #[test]
    fn default_provider_skips_disabled_and_falls_back() {
        let providers = [
            provider("broken", false, ProbeStatus::Ok),
            provider("unknown", true, ProbeStatus::Unknown),
        ];
        assert_eq!(
            pick_default_provider(&providers).map(|p| &p.id),
            Some(&"unknown".to_owned())
        );

        let none_enabled = [provider("off", false, ProbeStatus::Ok)];
        assert!(pick_default_provider(&none_enabled).is_none());
        assert!(pick_default_provider(&[]).is_none());
    }

    #[test]
    fn stall_messages_name_the_budget() {
        let timeouts = TurnTimeouts {
            first_chunk: Duration::from_secs(45),
            idle: Duration::from_millis(300),
        };
        let first = stall_message(Some(Stalled::FirstChunk), timeouts).expect("有文案");
        assert!(first.contains("45 秒"), "{first}");
        let idle = stall_message(Some(Stalled::Idle), timeouts).expect("有文案");
        // 毫秒级预算印成「0 秒」会让人以为配置没生效。
        assert!(idle.contains("300 毫秒"), "{idle}");
        assert!(stall_message(None, timeouts).is_none());
    }

    fn message(role: MessageRole, content: &str, status: MessageStatus) -> Message {
        Message {
            id: format!("m-{content}"),
            conversation_id: "c1".into(),
            seq: 0,
            role,
            content: content.into(),
            status,
            stop_reason: None,
            error_code: None,
            created_at: String::new(),
            parts: Vec::new(),
        }
    }

    fn user(content: &str) -> Message {
        message(MessageRole::User, content, MessageStatus::Complete)
    }

    fn assistant(content: &str) -> Message {
        message(MessageRole::Assistant, content, MessageStatus::Complete)
    }

    #[test]
    fn replay_keeps_the_conversation_in_order() {
        let history = vec![user("我最近收了什么"), assistant("三条随记")];
        let prefix = replay_prefix(&history).expect("有内容可重放");
        // 正序：先用户后助手。倒序会让模型以为是自己先说的。
        let user_at = prefix.find("用户：我最近收了什么").expect("用户那句");
        let assistant_at = prefix.find("助手：三条随记").expect("助手那句");
        assert!(user_at < assistant_at, "{prefix}");
    }

    /// 失败的助手消息没有可信内容；空正文（工具调用型回答）也不该占位。
    #[test]
    fn replay_skips_failed_and_empty_messages() {
        let history = vec![
            user("第一问"),
            message(
                MessageRole::Assistant,
                "断开前的内容",
                MessageStatus::Failed,
            ),
            assistant("   "),
            assistant("真正的回答"),
        ];
        let prefix = replay_prefix(&history).expect("有内容可重放");
        assert!(!prefix.contains("断开前的内容"));
        assert!(prefix.contains("真正的回答"));
    }

    #[test]
    fn replay_takes_only_the_last_six_turns() {
        let mut history = Vec::new();
        for index in 0..10 {
            history.push(user(&format!("问题{index}")));
            history.push(assistant(&format!("回答{index}")));
        }
        let prefix = replay_prefix(&history).expect("有内容可重放");
        // 最近 6 轮 = 问题 4..9；更早的丢掉。
        assert!(!prefix.contains("问题3"), "不该重放第 7 轮以前的");
        assert!(prefix.contains("问题4"));
        assert!(prefix.contains("问题9"));
    }

    /// 超预算时丢最早的，保住最近一轮：下一句真正依赖的是近处上下文。
    #[test]
    fn replay_drops_the_oldest_when_over_budget() {
        let chunky = |marker: usize| format!("第{marker}轮{}", "字".repeat(REPLAY_ITEM_CHARS));
        let mut history = Vec::new();
        // 六轮都顶到单条上限，总量必然超过 6k 预算。
        for marker in 0..6 {
            history.push(user(&chunky(marker)));
            history.push(assistant(&chunky(marker)));
        }
        history.push(user("最近一句"));
        history.push(assistant("最近的回答"));

        let prefix = replay_prefix(&history).expect("有内容可重放");
        assert!(prefix.contains("最近一句"));
        assert!(!prefix.contains("第0轮"), "最早那一轮应该被预算挤掉");
        assert!(prefix.chars().count() <= REPLAY_BUDGET_CHARS + 200);
    }

    #[test]
    fn long_message_is_clipped_not_dropped() {
        let history = vec![user(&"长".repeat(REPLAY_ITEM_CHARS + 500))];
        let prefix = replay_prefix(&history).expect("有内容可重放");
        assert!(prefix.contains('…'), "超长消息应被裁剪并标记");
        assert!(prefix.chars().count() < REPLAY_BUDGET_CHARS);
    }

    #[test]
    fn empty_history_adds_nothing() {
        assert!(replay_prefix(&[]).is_none());
        assert_eq!(replay_prompt(&[], "现在这句"), "现在这句");
        let with_prefix = replay_prompt(&[user("上一句")], "现在这句");
        assert!(with_prefix.contains("上一句"));
        assert!(with_prefix.ends_with("[当前消息]\n现在这句"));
    }
}
