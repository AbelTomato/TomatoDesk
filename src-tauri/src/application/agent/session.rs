//! 会话生命周期：建会话 → 握手 → 发送 → 收事件 → 收尾。
//!
//! 这一层是 M1 的核心：它把 ACP 的 `session/update` 翻译成归一化事件、把每轮内容
//! 落到库里、把崩溃与取消收敛成三种终态。M2 换 harness 时这里不应该改。

use std::{
    collections::{HashMap, HashSet},
    fmt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, Notify, mpsc, watch};

use crate::{
    domain::agent::{
        AgentEvent, Conversation, ConversationSummary, DataScopes, HarnessKind, McpInjection,
        Message, MessagePartKind, MessageRole, MessageStatus, NewConversation, NewMessage,
        PlanEntry, ProbeStatus, Provider, ProviderEndpoint, ProviderEnv, ProviderKind, TitleSource,
    },
    infrastructure::{
        agent::{
            acp::{
                self, AcpClient, AcpError, AcpProcess, CANCEL_GRACE, SessionUpdate,
                SessionUpdateParams,
            },
            drivers::{self, DriverError, LaunchContext},
            provision,
        },
        db::{Database, DbError},
    },
};

use super::{
    gateway::GatewayRuntime,
    stream::StreamHub,
    title::{TitleModel, TitleService},
};

/// M1 的假 harness 标识。只在 `--features fixtures` 下写入，历史会话仍可能指向它。
pub const DEFAULT_PROVIDER_ID: &str = "fake";

/// 内置 harness 的固定 id。播种与「默认 harness」都按它认人。
pub const BUILTIN_PROVIDER_ID: &str = "tomato-agent";

/// Codex 的固定 id：v1.0.0 的第二个内置渠道。
pub const CODEX_PROVIDER_ID: &str = "codex";

/// `app_settings` 键：设置页选定的 harness。缺省表示「自动挑选」。
pub const SELECTED_PROVIDER_KEY: &str = "agent.selected_provider_id";
/// `app_settings` 键：新对话默认沿用的上次模型。
pub const LAST_MODEL_KEY: &str = "agent.last_model";

/// 对话相关的持久化偏好，存在 `app_settings` 的两个键里。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPreferences {
    /// 用户选定的 harness；`None` 表示自动挑选。
    pub selected_provider_id: Option<String>,
    /// 上次使用的模型；`None` 表示由网关首个模型兜底。
    pub last_model: Option<String>,
}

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
    /// 驱动层组装失败：网关没就绪、缺模型、这个 harness 还没接。
    Driver(DriverError),
    NotFound(&'static str),
    /// 入参问题：空消息、harness 被禁用等，用户能自己修。
    Invalid(String),
    /// 会话没建起来：harness 起不来或握手不对，已按 stderr 归类成人话。
    Launch {
        code: &'static str,
        message: String,
    },
}

impl AgentError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Database(_) => "database_error",
            Self::Acp(error) => error.code(),
            Self::Driver(error) => error.code(),
            Self::NotFound(_) => "not_found",
            Self::Invalid(_) => "invalid_request",
            Self::Launch { code, .. } => code,
        }
    }
}

impl fmt::Display for AgentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(error) => write!(formatter, "数据库操作失败：{error}"),
            Self::Acp(error) => write!(formatter, "{error}"),
            Self::Driver(error) => write!(formatter, "{error}"),
            Self::NotFound(entity) => write!(formatter, "{entity} 不存在"),
            Self::Invalid(message) => write!(formatter, "{message}"),
            Self::Launch { message, .. } => write!(formatter, "{message}"),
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

impl From<DriverError> for AgentError {
    fn from(error: DriverError) -> Self {
        Self::Driver(error)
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
    /// 网关运行时。驱动层靠它拿端口、令牌与模型列表；不注入时只有
    /// `custom` harness 起得来——TomatoAgent 会在组装阶段报「网关未就绪」。
    gateway: Option<Arc<GatewayRuntime>>,
    /// 标题总结模型入口（测试注入）；为 `None` 时走网关。
    title_model: Option<Arc<dyn TitleModel>>,
    /// 标题生成服务。网关或模型注入后重建，保证持有最新配置。
    titles: Arc<TitleService>,
    turn_timeouts: TurnTimeouts,
    client_version: &'static str,
}

/// 沙箱清理的统计。日志与测试都靠它回答「到底删了什么」，不必靠猜。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SandboxPrune {
    /// 删掉的 `<provider>/<conversation>` 目录数（含过期的 `probe`）。
    pub session_dirs: usize,
    /// 删掉的空 provider 目录数。
    pub provider_dirs: usize,
}

impl SandboxPrune {
    pub fn is_empty(&self) -> bool {
        self.session_dirs == 0 && self.provider_dirs == 0
    }
}

/// 探测专用目录名。它与会话 id 同层，清理时必须单独放行。
const PROBE_DIR_NAME: &str = "probe";

impl AgentRuntime {
    pub fn new(database: Database, hub: StreamHub, sandbox_root: PathBuf) -> Self {
        let titles = Arc::new(TitleService::new(database.clone(), hub.clone()));
        Self {
            database,
            hub,
            sessions: Mutex::new(HashMap::new()),
            sandbox_root,
            mcp_database: None,
            gateway: None,
            title_model: None,
            titles,
            turn_timeouts: TurnTimeouts::default(),
            client_version: env!("CARGO_PKG_VERSION"),
        }
    }

    /// 接上网关：`TOMATODESK_LLM_*` 三个必填从它取。
    pub fn with_gateway(mut self, gateway: Arc<GatewayRuntime>) -> Self {
        self.gateway = Some(gateway);
        self.rebuild_titles();
        self
    }

    /// 注入标题总结模型。集成测试用它避开真实网关；生产不调用。
    pub fn with_title_model(mut self, model: Arc<dyn TitleModel>) -> Self {
        self.title_model = Some(model);
        self.rebuild_titles();
        self
    }

    fn rebuild_titles(&mut self) {
        let mut titles = TitleService::new(self.database.clone(), self.hub.clone());
        if let Some(gateway) = &self.gateway {
            titles = titles.with_gateway(Arc::clone(gateway));
        }
        if let Some(model) = &self.title_model {
            titles = titles.with_model(Arc::clone(model));
        }
        self.titles = Arc::new(titles);
    }

    /// 覆盖静默预算。集成测试用毫秒级的值跑「卡住」的两条路径，不必真等 45 秒。
    pub fn with_turn_timeouts(mut self, timeouts: TurnTimeouts) -> Self {
        self.turn_timeouts = timeouts;
        self
    }

    /// 打开数据面：`session/new` 会带上 MCP server，Agent 因此能读工作站数据。
    ///
    /// 不注入时（测试）Agent 只能聊天，这与「没有写操作」一样是可接受的降级。
    pub fn with_mcp_database(mut self, path: impl Into<PathBuf>) -> Self {
        self.mcp_database = Some(path.into());
        self
    }

    /// 启动时把残留的 `streaming` 改成 `interrupted`。
    pub fn recover_interrupted(&self) -> Result<usize, AgentError> {
        Ok(self.database.agent_messages().interrupt_streaming()?)
    }

    /// 按库里的清单清掉沙箱里的孤儿目录。
    ///
    /// 布局是 `agent-sandbox/<provider>/<conversation>`，探测目录是
    /// `agent-sandbox/<provider>/probe`。会话被删、描述符被删、或库被重置后，
    /// 目录不会自己消失——Codex 的 `codex-home` 里带 sqlite，不清理会一直涨。
    ///
    /// **只在启动时调用**：那时没有运行中的 harness 进程，删目录不会撞上句柄占用。
    /// 运行期删会话走 `delete_conversation`，它自己会收掉目录。
    pub fn prune_sandbox(&self) -> Result<SandboxPrune, AgentError> {
        let mut report = SandboxPrune::default();
        if !self.sandbox_root.is_dir() {
            return Ok(report);
        }

        let known_providers = self
            .database
            .agent_providers()
            .list()?
            .into_iter()
            .map(|provider| provider.id)
            .collect::<HashSet<_>>();
        let known_conversations = self
            .database
            .agent_conversations()
            .all_refs()?
            .into_iter()
            // 反转成 `(provider_id, conversation_id)`：下面按目录层级查，顺序反了
            // 会把活会话当成孤儿删掉。
            .map(|(id, provider_id)| (provider_id, id))
            .collect::<HashSet<_>>();

        for provider_dir in subdirectories(&self.sandbox_root) {
            let Some(provider_id) = file_name_of(&provider_dir) else {
                continue;
            };
            let provider_known = known_providers.contains(&provider_id);

            for session_dir in subdirectories(&provider_dir) {
                let Some(name) = file_name_of(&session_dir) else {
                    continue;
                };
                // 探测目录只对还存在的描述符有意义；会话目录按 (provider, id) 认。
                // 描述符被删时连 `probe` 一起清，否则每删一个 harness 就留一份 sqlite。
                let keep = provider_known
                    && (name == PROBE_DIR_NAME
                        || known_conversations.contains(&(provider_id.clone(), name)));
                if keep {
                    continue;
                }
                if remove_dir_if_present(&session_dir) {
                    report.session_dirs += 1;
                }
            }

            // 一级目录只用 `remove_dir`：里面还有东西就留着，绝不递归删描述符目录。
            if !provider_known && std::fs::remove_dir(&provider_dir).is_ok() {
                report.provider_dirs += 1;
            }
        }

        Ok(report)
    }

    /// 启动时补齐内置描述符，再（仅开发构建）写入假 agent。
    ///
    /// v1.0.1 起内置描述符不再是「用户配置」：每次启动都按当前解析结果刷新命令，
    /// 设置页只展示状态、不提供编辑。这样才能修掉「旧库里存着上一个 Node 版本 /
    /// 上一个 target 目录的绝对路径，界面永远显示命令缺失」这一类问题。
    pub fn bootstrap_providers(&self) -> Result<(), AgentError> {
        self.ensure_builtin_provider()?;
        #[cfg(any(test, feature = "fixtures"))]
        self.seed_default_provider()?;
        Ok(())
    }

    /// 写入/刷新内置描述符。返回值表示这次有没有改动。
    ///
    /// 找不到可执行文件时照样写，但 `enabled=false` + `Missing`——静默不写会让用户
    /// 以为「这个功能不存在」，而不是「只是没装」。
    ///
    /// v1.0.0 只有两条内置渠道：TomatoAgent（随包分发）与 Codex（走用户装的 npx）。
    /// OpenCode 推迟到 v1.1，这里不播种——旧库里已有的描述符仍然能读。
    pub fn ensure_builtin_provider(&self) -> Result<bool, AgentError> {
        let tomato = self.refresh_builtin(self.tomato_agent_provider())?;
        let codex = self.refresh_builtin(self.codex_provider())?;
        Ok(tomato || codex)
    }

    /// 命令、参数或启用状态变了才写库；没变就一个字都不动。
    ///
    /// 命令变了说明上次的探测结论说的是旧路径，必须清成 `Unknown`：否则界面会一直
    /// 挂着「未找到可执行文件：<旧路径>」，而文件其实早就在新位置。
    fn refresh_builtin(&self, provider: Provider) -> Result<bool, AgentError> {
        let existing = self.database.agent_providers().get(&provider.id)?;
        let changed = match &existing {
            None => true,
            Some(old) => {
                old.command != provider.command
                    || old.args != provider.args
                    || old.enabled != provider.enabled
            }
        };
        if !changed {
            return Ok(false);
        }
        self.database.agent_providers().upsert(&provider)?;
        if existing.is_some() {
            self.database
                .agent_providers()
                .set_probe(&provider.id, ProbeStatus::Unknown, None)?;
        }
        Ok(true)
    }

    fn tomato_agent_provider(&self) -> Provider {
        let found = drivers::resolve_harness_binary("tomato-agent");
        let command = found
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "tomato-agent".to_owned());
        Provider {
            id: BUILTIN_PROVIDER_ID.to_owned(),
            kind: ProviderKind::Acp,
            harness: HarnessKind::TomatoAgent,
            label: "TomatoAgent".to_owned(),
            command,
            args: vec!["acp".to_owned()],
            cwd: self
                .sandbox_for(BUILTIN_PROVIDER_ID)
                .to_string_lossy()
                .into_owned(),
            env: vec![ProviderEnv::new("TOMATODESK_LOG_LEVEL", "info")],
            endpoint: ProviderEndpoint::Chat,
            mcp_injection: McpInjection::Acp,
            readonly: true,
            enabled: found.is_some(),
            probe_status: match found {
                Some(_) => ProbeStatus::Unknown,
                None => ProbeStatus::Missing,
            },
            last_error: found.is_none().then(|| {
                "未找到 tomato-agent 可执行文件：未随包安装，或在设置里指定路径".to_owned()
            }),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    /// Codex 走用户自己装的 `npx`：Desk 不打包它，只负责把配置投影到会话目录。
    ///
    /// `args` 留空是故意的——空参数让 driver 用默认的 `-y @zed-industries/codex-acp`。
    /// 这里存的是**当前**解析结果，下次启动会重新解析：Node 升级换了版本目录时，
    /// 旧绝对路径会失效，靠 `refresh_builtin` 自动改过来。
    fn codex_provider(&self) -> Provider {
        // `npx` 在 Windows 上只有 `npx.cmd`，交给 `resolve_program` 补扩展名。
        // 找不到也照样写描述符：设置页要能看到「有 Codex，只是缺 npx」。
        let found = acp::resolve_program("npx");
        let command = found
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "npx".to_owned());
        Provider {
            id: CODEX_PROVIDER_ID.to_owned(),
            kind: ProviderKind::Acp,
            harness: HarnessKind::Codex,
            label: "Codex".to_owned(),
            command,
            args: Vec::new(),
            cwd: self
                .sandbox_for(CODEX_PROVIDER_ID)
                .to_string_lossy()
                .into_owned(),
            env: Vec::new(),
            // Codex 只认 Responses 入口；Router 内部会把 chat/messages 上游翻译过来。
            endpoint: ProviderEndpoint::Responses,
            mcp_injection: McpInjection::Acp,
            readonly: true,
            enabled: found.is_some(),
            probe_status: match found {
                Some(_) => ProbeStatus::Unknown,
                None => ProbeStatus::Missing,
            },
            last_error: found
                .is_none()
                .then(|| "未找到 npx：Codex 需要 Node.js（含 npm），装好后重启 Desk".to_owned()),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    /// 写入 M1 的假 harness 描述符。
    ///
    /// 只在 `test` / `fixtures` 下存在：发布构建不该有任何一条指向假 agent 的描述符。
    /// 每次启动都 upsert：调试构建的可执行文件位置会变，命令要跟着刷新；
    /// 探测结果不受影响（upsert 不碰 `probe_status`）。
    #[cfg(any(test, feature = "fixtures"))]
    pub fn seed_default_provider(&self) -> Result<(), AgentError> {
        let command = acp::resolve_fixture_agent()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "fake-acp-agent".to_owned());
        let provider = Provider {
            id: DEFAULT_PROVIDER_ID.to_owned(),
            kind: ProviderKind::Acp,
            harness: HarnessKind::Custom,
            label: "假 Agent（M1）".to_owned(),
            command,
            args: Vec::new(),
            cwd: self
                .sandbox_for(DEFAULT_PROVIDER_ID)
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

    /// 读对话偏好：当前 harness 选择与上次模型。
    pub fn preferences(&self) -> Result<AgentPreferences, AgentError> {
        let settings = self.database.settings();
        let selected_provider_id = settings
            .get(SELECTED_PROVIDER_KEY)?
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty());
        let last_model = settings
            .get(LAST_MODEL_KEY)?
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty());
        Ok(AgentPreferences {
            selected_provider_id,
            last_model,
        })
    }

    /// 保存设置页的 harness 选择；`None` 清除选择，回到自动挑选。
    ///
    /// 只接受存在且启用的 harness：禁用项存进去后，新建会话会静默回退到别的
    /// harness，界面上的选中项与实际用的对不上。
    pub fn set_selected_provider(
        &self,
        provider_id: Option<&str>,
    ) -> Result<AgentPreferences, AgentError> {
        let settings = self.database.settings();
        match provider_id.map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => {
                let provider = self
                    .database
                    .agent_providers()
                    .get(id)?
                    .ok_or(AgentError::NotFound("agent provider"))?;
                if !provider.enabled {
                    return Err(AgentError::Invalid("harness 已被禁用".into()));
                }
                settings.set(SELECTED_PROVIDER_KEY, id)?;
            }
            None => {
                settings.delete(SELECTED_PROVIDER_KEY)?;
            }
        }
        self.preferences()
    }

    /// 记忆上次使用的模型，新对话默认沿用。
    pub fn set_last_model(&self, model: &str) -> Result<AgentPreferences, AgentError> {
        let model = model.trim();
        if model.is_empty() {
            return Err(AgentError::Invalid("模型不能为空".into()));
        }
        self.database.settings().set(LAST_MODEL_KEY, model)?;
        self.preferences()
    }

    /// 切换会话模型：更新库里的 `model`，并丢弃内存里的 harness 会话。
    ///
    /// 模型在 harness 进程启动时注入，换模型必须重建进程：下一次发送时
    /// `ensure_session` 会按新模型拉起进程，并按既有机制重放最近几轮。
    /// 生成中拒绝——这一轮还在跑，换模型会让库里的模型与当前回答对不上。
    pub async fn set_conversation_model(
        &self,
        conversation_id: &str,
        model: &str,
    ) -> Result<Conversation, AgentError> {
        let model = model.trim();
        if model.is_empty() {
            return Err(AgentError::Invalid("模型不能为空".into()));
        }
        // 全程持有 `sessions` 锁：判断空闲、落库、摘除会话之间不允许插入新的一轮。
        let mut sessions = self.sessions.lock().await;
        let existing = sessions.get(conversation_id).cloned();
        let turn_guard = match &existing {
            Some(session) => Some(session.turn.lock().await),
            None => None,
        };
        if turn_guard.as_ref().is_some_and(|turn| turn.is_some()) {
            return Err(AgentError::Invalid(
                "正在生成回复，请等这一轮结束后再切换模型".into(),
            ));
        }
        let conversation = self
            .database
            .agent_conversations()
            .set_model(conversation_id, model)?
            .ok_or(AgentError::NotFound("agent conversation"))?;
        drop(turn_guard);
        if let Some(session) = sessions.remove(conversation_id) {
            session.process.kill();
        }
        Ok(conversation)
    }

    /// 删会话：停进程、删消息（外键级联）、删会话目录。
    ///
    /// 顺序不能反：先杀进程再删目录，否则 Windows 上 harness 握着的 sqlite 会让
    /// 删除失败，而且它可能还在往里写。
    pub async fn delete_conversation(&self, conversation_id: &str) -> Result<(), AgentError> {
        let conversation = self
            .database
            .agent_conversations()
            .get(conversation_id)?
            .ok_or(AgentError::NotFound("agent conversation"))?;

        if let Some(session) = self.sessions.lock().await.remove(conversation_id) {
            session.process.kill();
        }

        self.database
            .agent_conversations()
            .delete(conversation_id)?;

        // 删不掉不算失败：库记录已经没了，这个目录下次启动会被当成孤儿清掉。
        if let Some(dir) = self.session_dir_of(&conversation.provider_id, conversation_id) {
            remove_dir_if_present(&dir);
        }
        Ok(())
    }

    /// 新建会话。解析顺序：显式传入 → 已选 harness / 记忆模型 → 自动兜底。
    ///
    /// 模型留空时沿用 `agent.last_model`；都没有就留空，由驱动层取网关首个模型。
    /// 全新安装没有偏好时，harness 落到 `pick_default_provider` 的结果。
    pub fn create_conversation(
        &self,
        provider_id: Option<&str>,
        model: Option<String>,
    ) -> Result<Conversation, AgentError> {
        let provider = self.resolve_provider(provider_id)?;
        if !provider.enabled {
            return Err(AgentError::Invalid("harness 已被禁用".into()));
        }
        let model = match model
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty())
        {
            Some(model) => model,
            None => self.preferences()?.last_model.unwrap_or_default(),
        };
        Ok(self
            .database
            .agent_conversations()
            .create(NewConversation {
                provider_id: provider.id,
                model,
                title: "新对话".into(),
            })?)
    }

    /// 挑 harness：指定了就用指定的；没指定时先用已选偏好，失效则回退自动挑选。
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
        // 已选偏好可能指向被删或禁用的 harness：回退到自动挑选，而不是报错。
        if let Some(selected) = self.preferences()?.selected_provider_id
            && let Some(provider) = providers
                .iter()
                .find(|provider| provider.id == selected && provider.enabled)
        {
            return Ok(provider.clone());
        }
        pick_default_provider(&providers).cloned().ok_or_else(|| {
            // 「一个都没启用」和「一条描述符都没有」给同一句：用户要做的事都是
            // 去设置页把某个 harness 打开或指定路径。
            AgentError::Invalid(
                "没有可用的 harness：请到设置页启用一个，或指定 tomato-agent 的可执行文件路径"
                    .into(),
            )
        })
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
            let completed = runtime
                .run_turn(conversation_id.clone(), message_id.clone(), text, history)
                .await;
            if completed && runtime.should_summarize_title(&conversation_id, &message_id) {
                runtime.titles.spawn_auto(conversation_id);
            }
        });

        Ok(assistant)
    }

    /// 首轮成功收尾后才自动总结一次标题：当前消息是会话里第一条完整完成的助手回复，
    /// 且标题仍是首条消息截断的占位。
    ///
    /// 收尾后再判断而不是发送时判断：首轮失败或取消时不会走到这里，重试成功的那条
    /// 才是第一条完成的回复，同样会触发；第二轮以后永远不是第一条，不会重复总结。
    fn should_summarize_title(&self, conversation_id: &str, message_id: &str) -> bool {
        let Ok(Some(conversation)) = self.database.agent_conversations().get(conversation_id)
        else {
            return false;
        };
        if conversation.title_source != TitleSource::FirstMessage {
            return false;
        }
        matches!(
            self.database
                .agent_messages()
                .first_completed_reply_id(conversation_id),
            Ok(Some(first)) if first == message_id
        )
    }

    /// 手动重命名：写入 `manual` 来源，返回更新后的摘要。
    pub fn rename_conversation(
        &self,
        conversation_id: &str,
        title: &str,
    ) -> Result<ConversationSummary, AgentError> {
        let title = title.trim();
        if title.is_empty() {
            return Err(AgentError::Invalid("标题不能为空".into()));
        }
        self.database
            .agent_conversations()
            .rename_title(conversation_id, title)?
            .ok_or(AgentError::NotFound("agent conversation"))
    }

    /// 手动重新生成标题：允许覆盖手动标题；失败或正在生成时返回 `None`。
    pub async fn regenerate_title(
        &self,
        conversation_id: &str,
    ) -> Result<Option<ConversationSummary>, AgentError> {
        if self
            .database
            .agent_conversations()
            .get(conversation_id)?
            .is_none()
        {
            return Err(AgentError::NotFound("agent conversation"));
        }
        Ok(self.titles.regenerate(conversation_id).await)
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
                //
                // 这里仍然返回 `Ok`：取消的目的（这一轮停下来）已经达到。把「对端
                // 慢了」当成调用失败，界面会在用户按 Esc 时弹一个错误，而实际上
                // 那一轮已经停了——用户看到的和发生的事正好相反。
                session.process.kill();
                Ok(())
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

    /// 组装启动上下文。探测与会话共用这一条路径，不允许各自拼一套 env。
    ///
    /// `session_dir` 必须区分会话：Codex 的 `CODEX_HOME` 建在它下面，
    /// 两个会话共用一个目录就会互相覆盖 `config.toml` 里的 `model`。
    async fn launch_context(
        &self,
        provider: &Provider,
        model: Option<&str>,
        session_dir: &Path,
    ) -> Result<LaunchContext, DriverError> {
        let endpoint = match &self.gateway {
            Some(gateway) => Some(gateway.endpoint().await),
            None => None,
        };
        drivers::plan(provider, model, endpoint.as_ref(), Some(session_dir))
    }

    /// 把 driver 生成的配置文件落盘，**必须在 spawn 之前**。
    ///
    /// 文件不存在时 Codex 会退回读 `~/.codex/config.toml`——那正是 Codex Desktop
    /// 正在用的配置，读错等于把 Desk 的会话接到用户的官方 API 上。
    fn write_config_files(&self, context: &LaunchContext) -> Result<(), AgentError> {
        for file in &context.files {
            if let Some(parent) = file.path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| AgentError::Invalid(format!("创建配置目录失败：{error}")))?;
            }
            std::fs::write(&file.path, &file.contents).map_err(|error| {
                AgentError::Invalid(format!("写入 {} 失败：{error}", file.path.display()))
            })?;
        }
        Ok(())
    }

    /// 探测单条描述符。文案分三类，直接决定用户下一步动作：
    /// 「没装」（可以重装/指路径）、「网关没起来」（去设置页）、
    /// 「起不来」（看配置，原样带出 harness 的话）。
    async fn probe_one(&self, provider: &Provider) -> (ProbeStatus, Option<String>) {
        if !executable_exists(&provider.command) {
            return (
                ProbeStatus::Missing,
                Some(format!("未找到可执行文件：{}", provider.command)),
            );
        }
        // 会话模型留空：探测只验证「能起来、能握手」，不该因为某个会话选了模型
        // 就用那个模型名去探——模型名对 harness 是否启动没有影响。
        // 目录用固定的 `probe`：探测不建会话，不该在库里留下一个会话 id 的目录。
        let session_dir = self.sandbox_for(&provider.id).join(PROBE_DIR_NAME);
        let context = match self.launch_context(provider, None, &session_dir).await {
            Ok(context) => context,
            // 组装阶段就失败：不起进程，直接给出原因。
            Err(error) => return (ProbeStatus::Failed, Some(error.to_string())),
        };
        if let Err(error) = self.write_config_files(&context) {
            return (ProbeStatus::Failed, Some(error.to_string()));
        }
        if acp::resolve_program(&context.command).is_none() {
            return (
                ProbeStatus::Missing,
                Some(format!("未找到可执行文件：{}", context.command)),
            );
        }
        // 「装」与「起」是两件事：npx 首次会把适配器（约 170MB）下载进缓存，
        // 这期间没有任何输出，10 秒预算只会在超时后报「没回话」——把「还没下载」
        // 说成「起不来」，用户会去查配置和版本，方向完全错。下载判定只看缓存目录，
        // 毫秒级，且不 spawn：探一次就杀进程，下载永远走不完。
        if let Some(pending) = provision::pending_install(&context.command, &context.args) {
            return (ProbeStatus::NotInstalled, Some(pending.message()));
        }
        match acp::spawn(&context.command, &context.args, &context.cwd, &context.env).await {
            Ok(spawned) => {
                let client = spawned.process.client();
                let result = acp::initialize(&client, self.client_version).await;
                let stderr = spawned.process.stderr_tail();
                spawned.process.kill();
                match result {
                    Ok(_) => (ProbeStatus::Ok, None),
                    Err(error) => (ProbeStatus::Failed, Some(with_stderr(&error, &stderr))),
                }
            }
            Err(error) => (ProbeStatus::Failed, Some(with_stderr(&error, &[]))),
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

    /// 会话专属目录。任何一段不合法（`..`、含分隔符）就返回 `None`，
    /// 调用方据此跳过删除——宁可留一个目录，也不能删到沙箱外面。
    fn session_dir_of(&self, provider_id: &str, conversation_id: &str) -> Option<PathBuf> {
        let provider = safe_component(provider_id)?;
        let conversation = safe_component(conversation_id)?;
        Some(self.sandbox_for(provider).join(conversation))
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

        let session_dir = self.sandbox_for(&provider.id).join(conversation_id);
        let context = self
            .launch_context(&provider, Some(conversation.model.as_str()), &session_dir)
            .await?;
        // 配置文件先落盘再起进程：Codex 只在启动时读 `config.toml`，
        // 晚一步写进去，这一轮就会用上一份配置（或用户 `~/.codex` 的那份）。
        self.write_config_files(&context)?;
        let sandbox = context.cwd.clone();
        let spawned = acp::spawn(&context.command, &context.args, &sandbox, &context.env).await?;
        let client = spawned.process.client();

        let info = match acp::initialize(&client, self.client_version).await {
            Ok(info) => info,
            Err(error) => {
                // 首次下载期间对端一个字都不吐，initialize 必然超时。这时按 stderr
                // 归类只会得到「没在预算内回话」，把用户送去查版本；真相是包还没下完。
                // 先看缓存目录，再决定这句话怎么说。
                let pending = provision::pending_install(&context.command, &context.args);
                let (status, code, message) = match pending {
                    Some(pending) => (
                        ProbeStatus::NotInstalled,
                        "harness_not_installed",
                        pending.message(),
                    ),
                    None => {
                        let failure =
                            super::failure::classify(&error, &spawned.process.stderr_tail());
                        (ProbeStatus::Failed, failure.code, failure.message)
                    }
                };
                spawned.process.kill();
                self.record_probe_message(&provider.id, status, Some(&message));
                return Err(AgentError::Launch { code, message });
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
                let failure = super::failure::classify(&error, &spawned.process.stderr_tail());
                spawned.process.kill();
                self.record_probe_message(
                    &provider.id,
                    ProbeStatus::Failed,
                    Some(&failure.message),
                );
                return Err(AgentError::Launch {
                    code: failure.code,
                    message: failure.message,
                });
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
        match super::context::build(&self.database, &DataScopes::default()) {
            Ok(snapshot) if !snapshot.is_empty() => Some(snapshot),
            Ok(_) => None,
            Err(error) => {
                eprintln!("[tomatodesk] 组装工作站快照失败：{error}");
                None
            }
        }
    }

    /// 归类过的失败说明直接落库：探测徽标的悬停提示与错误横幅用同一句话。
    fn record_probe_message(&self, provider_id: &str, status: ProbeStatus, message: Option<&str>) {
        let _ = self
            .database
            .agent_providers()
            .set_probe(provider_id, status, message);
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
        self: &Arc<Self>,
        conversation_id: String,
        message_id: String,
        text: String,
        history: Vec<Message>,
    ) -> bool {
        let session = match self.ensure_session(&conversation_id).await {
            Ok(session) => session,
            Err(error) => {
                self.fail_turn(&conversation_id, &message_id, &error);
                return false;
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
        let prompt_text = if session.replay_pending.swap(false, Ordering::SeqCst) {
            replay_prompt(&history, &text)
        } else {
            text
        };

        // harness 不支持 `session/new.systemPrompt` 时，快照走首条 prompt。
        // 顺序是「快照 → 历史 → 当前问题」：先给背景，再给对话，最后给这一问。
        let prompt_text = prefix_pending_snapshot(prompt_text, &session.snapshot_pending, || {
            self.snapshot_text()
        });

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

        let completed_normally = match result {
            Ok(stop_reason) => {
                let status = if stop_reason == "cancelled" {
                    MessageStatus::Interrupted
                } else {
                    MessageStatus::Complete
                };
                let completed = status == MessageStatus::Complete;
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
                completed
            }
            Err(error) => {
                // 用户取消后强杀进程会得到 `Exited`：这是「已停止」，不是「失败」。
                let stopped = cancelled || matches!(error, AcpError::Cancelled);
                // 失败才归类：分类要用 harness 的 stderr 尾巴，而「已停止」不需要解释。
                let failure = (!stopped)
                    .then(|| super::failure::classify(&error, &session.process.stderr_tail()));
                let (status, code) = if stopped {
                    (MessageStatus::Interrupted, "cancelled")
                } else {
                    let code = failure
                        .as_ref()
                        .map(|failure| failure.code)
                        .unwrap_or("failed");
                    (MessageStatus::Failed, code)
                };
                let reason = if stopped { Some("cancelled") } else { None };
                let _ = self.database.agent_messages().finalize(
                    &message_id,
                    status,
                    &content,
                    reason,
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
                            .or_else(|| failure.map(|failure| failure.message))
                            .unwrap_or_else(|| error.to_string()),
                    });
                } else {
                    self.hub.send(AgentEvent::TurnCompleted {
                        conversation_id,
                        message_id,
                        stop_reason: "cancelled".to_owned(),
                    });
                }
                false
            }
        };

        session.turn_finished.notify_waiters();
        completed_normally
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

/// 首条 prompt 前置工作站快照，之后不再带。
///
/// 标记**先消费再取快照**：取快照要查库，而「已经带过一次」是确定的，重复查库没有意义。
/// 快照组装失败（`None`）也算消费过——每轮重试一次组装只会让每轮都慢一点。
fn prefix_pending_snapshot(
    prompt: String,
    pending: &AtomicBool,
    snapshot: impl FnOnce() -> Option<String>,
) -> String {
    if !pending.swap(false, Ordering::SeqCst) {
        return prompt;
    }
    match snapshot() {
        Some(snapshot) => format!("{snapshot}\n\n{prompt}"),
        None => prompt,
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

/// 没指定 harness 时的挑选顺序：探测通过优先，其次按 harness 优先级，最后按 id 稳定排序。
///
/// 「探测通过优先」不是锦上添花：描述符里可能躺着装了一半的 harness，
/// 随手挑中它，新建的会话第一条消息就失败，而用户只是点了「新对话」。
///
/// 「harness 优先级」解决另一个坑：库里可能同时有 `fake`（fixtures 或历史升级）
/// 和 `tomato-agent`，两者都 `ok` 时按 id 排序会挑到 `fake`——界面上表现为
/// 「能聊天但一个工具都没有」。
fn pick_default_provider(providers: &[Provider]) -> Option<&Provider> {
    providers
        .iter()
        .filter(|provider| provider.enabled)
        .min_by_key(|provider| {
            (
                // 先排除「这台机器上根本跑不起来」的：内置 Agent 不可用时，
                // 与其把会话建在一个必然失败的 harness 上，不如回落到能用的那条。
                u8::from(matches!(
                    provider.probe_status,
                    ProbeStatus::Missing | ProbeStatus::NotInstalled
                )),
                u8::from(provider.probe_status != ProbeStatus::Ok),
                provider.harness.priority(),
                provider.id.as_str(),
            )
        })
}

/// 拼错误说明：原话 + harness 的最后几行 stderr。
///
/// TomatoAgent 缺配置时是「退出码 2 + `missing config: <变量>`」写在 stderr 上的，
/// 只给「进程已退出（code 2）」用户无从下手。
fn with_stderr(error: &AcpError, tail: &[String]) -> String {
    const TAIL_LINES: usize = 5;
    let message = error.to_string();
    let kept = tail
        .iter()
        .filter(|line| !line.trim().is_empty())
        .cloned()
        .collect::<Vec<_>>();
    if kept.is_empty() {
        return message;
    }
    let start = kept.len().saturating_sub(TAIL_LINES);
    format!("{message}\n{}", kept[start..].join("\n"))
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
        // ACP 的 `env` 是 `[{name, value}]`，不是对象：写成 map 会被对端的 schema
        // 判成「不是 stdio server」，整个 `session/new` 直接 -32602。
        "env": [{ "name": "TOMATODESK_DB_PATH", "value": database.to_string_lossy() }],
    })
}

/// 命令是否可能被找到。真正的可用性靠 spawn + 握手验证。
///
/// 与 spawn 共用同一个解析器：两处各写一套会出现「探测说没装、会话却起来了」
/// 或者反过来的鬼故事。
fn executable_exists(command: &str) -> bool {
    acp::resolve_program(command).is_some()
}

/// 目录名只接受单层片段。
///
/// `provider_id` 是用户可自定义的，`..` 或 `a/b` 拼进 `sandbox_root` 会跳到沙箱
/// 外面——所有按库里的 id 删目录的入口都必须先过这一关。
fn safe_component(name: &str) -> Option<&str> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    if name.contains(['/', '\\', ':']) {
        return None;
    }
    Some(name)
}

/// 删目录，不存在或删不掉都不算错。
///
/// 符号链接只删链接本身：删链接的目标从来不是调用方的意图。失败留给下次启动的
/// 孤儿清理——那里不会撞上「进程还握着 sqlite」这种时序问题。
fn remove_dir_if_present(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => std::fs::remove_file(path).is_ok(),
        Ok(metadata) if metadata.is_dir() => std::fs::remove_dir_all(path).is_ok(),
        _ => false,
    }
}

/// 一层子目录。读不到就是空：清理不该因为权限或路径问题中断。
fn subdirectories(parent: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    entries
        .flatten()
        // `file_type` 不跟随符号链接：链接不是目录，也就不会进清理名单。
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

fn file_name_of(path: &Path) -> Option<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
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
        // ACP v1 的 `env` 是 `EnvVariable[]`；对象形态会被 schema 拒掉。
        assert_eq!(entry["env"][0]["name"], "TOMATODESK_DB_PATH");
        assert_eq!(entry["env"][0]["value"], "C:/Data/tomatodesk.sqlite3");
        assert!(entry["env"].is_array());
        // 不能带 HTTP 形状的字段：两种形状混写会让 harness 解析失败。
        assert!(entry.get("type").is_none());
        assert!(entry.get("url").is_none());
    }

    fn provider(id: &str, enabled: bool, probe_status: ProbeStatus) -> Provider {
        Provider {
            id: id.to_owned(),
            kind: ProviderKind::Acp,
            harness: HarnessKind::Custom,
            label: id.to_owned(),
            command: "harness".to_owned(),
            args: Vec::new(),
            cwd: String::new(),
            env: Vec::new(),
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

    /// 两者都 `ok` 时按 harness 优先级挑：纯 id 排序会挑到 `fake`，
    /// 表现为「能聊天但一个工具都没有」。
    #[test]
    fn default_provider_prefers_tomato_agent_over_fixtures() {
        let mut fake = provider("fake", true, ProbeStatus::Ok);
        fake.harness = HarnessKind::Custom;
        let mut tomato = provider("tomato-agent", true, ProbeStatus::Ok);
        tomato.harness = HarnessKind::TomatoAgent;
        let providers = [fake, tomato];
        assert_eq!(
            pick_default_provider(&providers).map(|p| p.id.as_str()),
            Some("tomato-agent")
        );
    }

    /// 全新安装没有偏好：harness 落到自动挑选，模型留空由驱动层取网关首个模型。
    #[tokio::test]
    async fn new_conversation_without_preferences_falls_back_to_defaults() {
        let sandbox = Sandbox::new();
        let runtime = runtime_for(&sandbox);
        runtime
            .database
            .agent_providers()
            .upsert(&provider("b", true, ProbeStatus::Ok))
            .unwrap();
        runtime
            .database
            .agent_providers()
            .upsert(&provider("a", true, ProbeStatus::Ok))
            .unwrap();

        let conversation = runtime
            .create_conversation(None, None)
            .expect("conversation");
        assert_eq!(conversation.provider_id, "a");
        assert_eq!(conversation.model, "");
    }

    #[tokio::test]
    async fn selected_provider_wins_over_the_default_and_explicit_wins_over_selection() {
        let sandbox = Sandbox::new();
        let runtime = runtime_for(&sandbox);
        for id in ["a", "b"] {
            runtime
                .database
                .agent_providers()
                .upsert(&provider(id, true, ProbeStatus::Ok))
                .unwrap();
        }
        runtime.set_selected_provider(Some("b")).expect("select");

        let conversation = runtime
            .create_conversation(None, None)
            .expect("conversation");
        assert_eq!(conversation.provider_id, "b");

        let explicit = runtime
            .create_conversation(Some("a"), None)
            .expect("conversation");
        assert_eq!(explicit.provider_id, "a");
    }

    /// 偏好里存着已删除或被禁用的 harness：回退到自动挑选，而不是报错。
    #[tokio::test]
    async fn stale_selected_provider_falls_back_to_the_default() {
        let sandbox = Sandbox::new();
        let runtime = runtime_for(&sandbox);
        runtime
            .database
            .agent_providers()
            .upsert(&provider("a", true, ProbeStatus::Ok))
            .unwrap();
        runtime
            .database
            .agent_providers()
            .upsert(&provider("b", false, ProbeStatus::Ok))
            .unwrap();

        runtime
            .database
            .settings()
            .set(SELECTED_PROVIDER_KEY, "ghost")
            .unwrap();
        let conversation = runtime
            .create_conversation(None, None)
            .expect("conversation");
        assert_eq!(conversation.provider_id, "a");

        runtime
            .database
            .settings()
            .set(SELECTED_PROVIDER_KEY, "b")
            .unwrap();
        let conversation = runtime
            .create_conversation(None, None)
            .expect("conversation");
        assert_eq!(conversation.provider_id, "a");
    }

    #[tokio::test]
    async fn new_conversation_uses_the_remembered_model_unless_one_is_passed() {
        let sandbox = Sandbox::new();
        let runtime = runtime_for(&sandbox);
        runtime
            .database
            .agent_providers()
            .upsert(&provider("a", true, ProbeStatus::Ok))
            .unwrap();
        runtime.set_last_model(" m1 ").expect("remember");

        let conversation = runtime
            .create_conversation(Some("a"), None)
            .expect("conversation");
        assert_eq!(conversation.model, "m1");

        let explicit = runtime
            .create_conversation(Some("a"), Some(" m2 ".into()))
            .expect("conversation");
        assert_eq!(explicit.model, "m2");
        // 显式选择不覆盖记忆：记忆只在偏好写入时更新。
        assert_eq!(
            runtime.preferences().unwrap().last_model.as_deref(),
            Some("m1")
        );
    }

    #[tokio::test]
    async fn preferences_only_accept_enabled_providers_and_non_empty_models() {
        let sandbox = Sandbox::new();
        let runtime = runtime_for(&sandbox);
        runtime
            .database
            .agent_providers()
            .upsert(&provider("a", true, ProbeStatus::Ok))
            .unwrap();
        runtime
            .database
            .agent_providers()
            .upsert(&provider("off", false, ProbeStatus::Ok))
            .unwrap();

        assert_eq!(runtime.preferences().unwrap(), AgentPreferences::default());
        assert!(matches!(
            runtime.set_selected_provider(Some("ghost")),
            Err(AgentError::NotFound(_))
        ));
        assert!(matches!(
            runtime.set_selected_provider(Some("off")),
            Err(AgentError::Invalid(_))
        ));
        assert!(matches!(
            runtime.set_last_model("   "),
            Err(AgentError::Invalid(_))
        ));

        let saved = runtime.set_selected_provider(Some(" a ")).expect("select");
        assert_eq!(saved.selected_provider_id.as_deref(), Some("a"));
        let cleared = runtime.set_selected_provider(None).expect("clear");
        assert_eq!(cleared.selected_provider_id, None);
    }

    #[tokio::test]
    async fn switching_model_updates_the_stored_model() {
        let sandbox = Sandbox::new();
        let runtime = runtime_for(&sandbox);
        let conversation = seed_conversation(&runtime, "codex");

        let updated = runtime
            .set_conversation_model(&conversation.id, " m2 ")
            .await
            .expect("switch");
        assert_eq!(updated.model, "m2");
        let stored = runtime
            .database
            .agent_conversations()
            .get(&conversation.id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.model, "m2");

        assert!(matches!(
            runtime.set_conversation_model("nope", "m2").await,
            Err(AgentError::NotFound(_))
        ));
        assert!(matches!(
            runtime.set_conversation_model(&conversation.id, "  ").await,
            Err(AgentError::Invalid(_))
        ));
        let stored = runtime
            .database
            .agent_conversations()
            .get(&conversation.id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.model, "m2");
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

    /// 快照只随首条 prompt 走：第二轮再带一次，等于把工作站数据重复塞进上下文。
    #[test]
    fn snapshot_goes_out_only_with_the_first_prompt() {
        let pending = AtomicBool::new(true);
        let first = prefix_pending_snapshot("第一问".to_owned(), &pending, || {
            Some("【工作站快照】".to_owned())
        });
        assert!(first.starts_with("【工作站快照】"), "{first}");
        assert!(first.ends_with("第一问"), "{first}");
        assert!(!pending.load(Ordering::SeqCst));

        let second = prefix_pending_snapshot("第二问".to_owned(), &pending, || {
            panic!("标记已消费，不该再取快照")
        });
        assert_eq!(second, "第二问");
    }

    /// 快照组装失败也算消费过：每轮重试组装只会让每轮都多查一次库。
    #[test]
    fn missing_snapshot_still_consumes_the_flag() {
        let pending = AtomicBool::new(true);
        let prompt = prefix_pending_snapshot("第一问".to_owned(), &pending, || None);
        assert_eq!(prompt, "第一问");
        assert!(!pending.load(Ordering::SeqCst));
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

    /// 清理用的临时沙箱：每个用例一个独立目录，失败时也不会互相踩。
    struct Sandbox {
        root: PathBuf,
    }

    impl Sandbox {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("tomatodesk-sandbox-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(root.join("agent-sandbox")).unwrap();
            Self { root }
        }

        fn sandbox_root(&self) -> PathBuf {
            self.root.join("agent-sandbox")
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// 清理只关心目录，事件没人收。
    struct SilentSink;

    impl crate::application::agent::stream::EventSink for SilentSink {
        fn emit(&self, _batch: &crate::domain::agent::StreamBatch) {}
    }

    fn runtime_for(sandbox: &Sandbox) -> AgentRuntime {
        let database = Database::open(sandbox.root.join("tomatodesk.sqlite3")).expect("能建库");
        let hub = StreamHub::start_in_current_runtime(Arc::new(SilentSink));
        AgentRuntime::new(database, hub, sandbox.sandbox_root())
    }

    fn seed_conversation(runtime: &AgentRuntime, provider_id: &str) -> Conversation {
        runtime
            .database
            .agent_providers()
            .insert_if_absent(&provider(provider_id, true, ProbeStatus::Ok))
            .unwrap();
        runtime
            .database
            .agent_conversations()
            .create(NewConversation {
                provider_id: provider_id.to_owned(),
                model: "m1".to_owned(),
                title: "会话".to_owned(),
            })
            .unwrap()
    }

    /// 孤儿清理只认库里的清单：活会话与 `probe` 留着，其余一律收掉。
    #[tokio::test]
    async fn prune_keeps_live_dirs_and_drops_orphans() {
        let sandbox = Sandbox::new();
        let runtime = runtime_for(&sandbox);
        let conversation = seed_conversation(&runtime, "codex");

        let root = sandbox.sandbox_root();
        for dir in [
            format!("codex/{}", conversation.id),
            "codex/probe".to_owned(),
            "codex/orphan".to_owned(),
            "ghost".to_owned(),
            // 描述符没了，探测目录也是垃圾：Codex 的 probe 里同样有 sqlite。
            "ghost/probe".to_owned(),
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }

        let report = runtime.prune_sandbox().expect("能清理");
        assert_eq!(report.session_dirs, 2, "codex/orphan 与 ghost/probe");
        assert_eq!(report.provider_dirs, 1, "ghost 清空后整目录收掉");
        assert!(root.join("codex").join(&conversation.id).is_dir());
        assert!(root.join("codex/probe").is_dir());
        assert!(!root.join("codex/orphan").exists());
        assert!(!root.join("ghost").exists());
    }

    /// 删会话必须连目录一起收：Codex 的 `codex-home` 里是 sqlite，留着会一直涨。
    #[tokio::test]
    async fn delete_conversation_removes_row_and_sandbox_dir() {
        let sandbox = Sandbox::new();
        let runtime = runtime_for(&sandbox);
        let conversation = seed_conversation(&runtime, "codex");

        let dir = sandbox.sandbox_root().join("codex").join(&conversation.id);
        std::fs::create_dir_all(dir.join("codex-home")).unwrap();

        runtime
            .delete_conversation(&conversation.id)
            .await
            .expect("能删");

        assert!(
            runtime
                .database
                .agent_conversations()
                .get(&conversation.id)
                .unwrap()
                .is_none()
        );
        assert!(!dir.exists());
    }

    #[tokio::test]
    async fn deleting_a_missing_conversation_is_an_error() {
        let sandbox = Sandbox::new();
        let runtime = runtime_for(&sandbox);
        let error = runtime.delete_conversation("nope").await.unwrap_err();
        assert!(matches!(error, AgentError::NotFound(_)));
    }

    /// 没有沙箱目录时清理是 no-op：首次启动不该因为「目录还不存在」报错。
    #[tokio::test]
    async fn prune_is_a_noop_without_a_sandbox() {
        let sandbox = Sandbox::new();
        let runtime = runtime_for(&sandbox);
        std::fs::remove_dir_all(sandbox.sandbox_root()).unwrap();
        assert!(runtime.prune_sandbox().expect("能清理").is_empty());
    }

    /// 目录名来自库，而描述符 id 是用户可自定义的：`..` 必须被挡住。
    #[test]
    fn sandbox_names_reject_traversal() {
        assert_eq!(safe_component(" codex "), Some("codex"));
        for bad in ["", "  ", ".", "..", "a/b", "a\\b", "C:", "../etc"] {
            assert_eq!(safe_component(bad), None, "{bad}");
        }
    }

    /// 内置描述符每次启动都按当前解析结果刷新：旧库里失效的绝对路径要自愈。
    ///
    /// 真实案例：v1.0.0 把 `src-tauri\target\debug\tomato-agent.exe` 写进库，
    /// target 迁到 `build-cache` 后文件不存在，而播种只补不覆盖，界面永远显示
    /// 「命令缺失」——用户既看不懂也无从修。
    #[tokio::test]
    async fn builtin_command_is_refreshed_when_the_stored_path_is_stale() {
        let sandbox = Sandbox::new();
        let runtime = runtime_for(&sandbox);
        runtime.bootstrap_providers().expect("播种");

        let before = runtime
            .providers()
            .unwrap()
            .into_iter()
            .find(|provider| provider.id == BUILTIN_PROVIDER_ID)
            .expect("内置描述符");
        let mut stale = before.clone();
        stale.command = "C:/definitely/not/here/tomato-agent.exe".into();
        runtime
            .database
            .agent_providers()
            .upsert(&stale)
            .expect("写坏路径");
        runtime
            .database
            .agent_providers()
            .set_probe(BUILTIN_PROVIDER_ID, ProbeStatus::Missing, Some("旧路径"))
            .expect("写旧结论");

        runtime.bootstrap_providers().expect("再启动一次");

        let after = runtime
            .providers()
            .unwrap()
            .into_iter()
            .find(|provider| provider.id == BUILTIN_PROVIDER_ID)
            .expect("内置描述符");
        assert_eq!(after.command, before.command, "命令要刷新回当前解析结果");
        assert_eq!(
            after.probe_status,
            ProbeStatus::Unknown,
            "命令变了，旧的探测结论必须清掉"
        );
    }
}
