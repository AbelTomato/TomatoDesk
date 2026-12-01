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
};

use serde_json::{Value, json};
use tokio::sync::{Mutex, Notify, mpsc};

use crate::{
    domain::agent::{
        AgentEvent, Conversation, ConversationSummary, McpInjection, Message, MessagePartKind,
        MessageRole, MessageStatus, NewConversation, NewMessage, PlanEntry, ProbeStatus, Provider,
        ProviderEndpoint, ProviderKind,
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
    /// 用户按过取消。取消超时强杀进程时，据此把终态判成「已停止」而不是「失败」。
    cancel_requested: AtomicBool,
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
            client_version: env!("CARGO_PKG_VERSION"),
        }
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

    pub fn create_conversation(&self, model: Option<String>) -> Result<Conversation, AgentError> {
        let provider = self
            .database
            .agent_providers()
            .get(DEFAULT_PROVIDER_ID)?
            .ok_or(AgentError::NotFound("agent provider"))?;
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
            runtime.run_turn(conversation_id, message_id, text).await;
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
        let session_id =
            match acp::new_session(&client, &sandbox.to_string_lossy(), self.mcp_servers()).await {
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

        let session = Arc::new(AgentSession {
            conversation_id: conversation_id.to_owned(),
            session_id: session_id.clone(),
            client,
            process: Arc::new(spawned.process),
            turn: Mutex::new(None),
            turn_finished: Notify::new(),
            cancel_requested: AtomicBool::new(false),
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
    async fn run_turn(self: Arc<Self>, conversation_id: String, message_id: String, text: String) {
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

        let result = acp::prompt(&session.client, &session.session_id, text).await;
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
                        message: error.to_string(),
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
}
