//! 启动上下文组装：把「描述符 + 会话 + 网关」投影成「命令 + 参数 + cwd + env」。
//!
//! **这里是全仓唯一按 harness 分支的地方。** 判据（跨仓计划第 22 条）：把默认 harness
//! 从 `fake` 换成 TomatoAgent、再换成 Codex，`domain` 与 `application` 两层不该为
//! 「换 harness」改一行。所以 `session.rs` 只调 [`plan`]，不允许出现 `match harness`。
//!
//! 每个 driver 负责三件事，缺一个都起不来：
//!
//! 1. **参数形态**：`tomato-agent` 要 `acp` 子命令，Codex 要 `npx` 拉起的 acp 适配器。
//! 2. **环境变量**：TomatoAgent 的契约 §8 三个必填缺一即退出码 2。
//! 3. **配置文件**：Codex 与 OpenCode 只认自己的配置文件（M5），M4 恒为空。

pub mod codex;
pub mod tomato_agent;

use std::{
    fmt,
    path::{Path, PathBuf},
};

use crate::domain::agent::{HarnessKind, Provider};

use super::endpoint::GatewayEndpoint;

/// 需要落盘的配置文件。Codex 的 `config.toml`、OpenCode 的 json 用它；
/// M4 的 TomatoAgent 走纯环境变量，恒为空。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigFile {
    pub path: PathBuf,
    pub contents: String,
}

/// 一次启动所需的全部入参。探测与会话拿的是同一份，不允许各自拼一套。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchContext {
    pub command: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub files: Vec<ConfigFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverError {
    /// 描述符形状不合法（空命令、密钥进了 env）。
    Invalid(String),
    /// 网关没就绪。**在 spawn 之前**就失败，不起一个必然 401 的进程。
    GatewayNotReady(String),
    /// 连启动参数都凑不齐（网关没列出模型）。原样带出缺什么。
    MissingConfig(String),
    /// 这个 harness 在 M4 里还没接。
    Unsupported(String),
}

impl DriverError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Invalid(_) => "invalid_provider",
            Self::GatewayNotReady(_) => "gateway_not_ready",
            Self::MissingConfig(_) => "missing_config",
            Self::Unsupported(_) => "unsupported_harness",
        }
    }
}

impl fmt::Display for DriverError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => write!(formatter, "{message}"),
            Self::GatewayNotReady(detail) => match detail.is_empty() {
                true => write!(formatter, "网关未就绪"),
                false => write!(formatter, "网关未就绪：{detail}"),
            },
            Self::MissingConfig(detail) => write!(formatter, "{detail}"),
            Self::Unsupported(message) => write!(formatter, "{message}"),
        }
    }
}

impl std::error::Error for DriverError {}

/// 按 harness 分派。`model` 是会话选定的模型，留空时由 driver 自己回退。
///
/// `session_dir` 是这次启动专属的目录（`agent-sandbox/<provider>/<conversation>`，
/// 探测时是 `probe`）。只有需要写配置文件的 harness 用它：Codex 的 `CODEX_HOME`
/// 必须按会话隔离，否则同一份 `config.toml` 会被不同模型的会话互相覆盖。
pub fn plan(
    provider: &Provider,
    model: Option<&str>,
    gateway: Option<&GatewayEndpoint>,
    session_dir: Option<&Path>,
) -> Result<LaunchContext, DriverError> {
    provider.validate().map_err(DriverError::Invalid)?;
    match provider.harness {
        HarnessKind::TomatoAgent => tomato_agent::plan(provider, model, gateway),
        HarnessKind::Codex => codex::plan(provider, model, gateway, session_dir),
        HarnessKind::Opencode => Err(DriverError::Unsupported(
            "OpenCode 推迟到 v1.1：v1.0.0 只发 Codex 与 TomatoAgent，两条渠道共用 Router 的模型池"
                .into(),
        )),
        // 任意 ACP harness：只透传描述符里的 env，不做投影——
        // Desk 不知道它的变量名叫什么，猜一个反而会覆盖掉用户自己填的值。
        HarnessKind::Custom => Ok(passthrough(provider)),
    }
}

/// 描述符字段直接当启动参数。`Custom` 与「只透传」的路径共用。
fn passthrough(provider: &Provider) -> LaunchContext {
    LaunchContext {
        command: provider.command.trim().to_owned(),
        args: provider.args.clone(),
        cwd: PathBuf::from(provider.cwd.trim()),
        env: provider
            .env
            .iter()
            .map(|item| (item.name.clone(), item.value.clone()))
            .collect(),
        files: Vec::new(),
    }
}

/// 写入（或覆盖）一个环境变量。
///
/// 必须先去重再追加：`Command::envs` 里同名后写的赢，但依赖「顺序恰好对」太脆，
/// 而且重复项会让排查时看到的 env 有两份。
pub(crate) fn set_env(env: &mut Vec<(String, String)>, name: &str, value: impl Into<String>) {
    env.retain(|(existing, _)| existing != name);
    env.push((name.to_owned(), value.into()));
}

/// 沙箱目录：描述符里的 `cwd`。空值已在 `validate()` 拦下，这里只做兜底。
pub(crate) fn sandbox_of(provider: &Provider) -> Result<PathBuf, DriverError> {
    let cwd = provider.cwd.trim();
    if cwd.is_empty() {
        return Err(DriverError::Invalid("沙箱目录不能为空".into()));
    }
    Ok(Path::new(cwd).to_path_buf())
}

/// 找随包分发的 harness 可执行文件。`name` 是包内目录名，例如 `tomato-agent`。
///
/// 顺序与 `router::resolve_binary` 一致，多一层「onedir 子目录」：
///
/// 1. `TOMATODESK_<NAME>_BIN`（`tomato-agent` → `TOMATODESK_TOMATO_AGENT_BIN`）
/// 2. 主程序同级 `<name>/<name>.exe`
/// 3. 主程序同级 `resources/<name>/<name>.exe`
/// 4. 调试构建猜兄弟仓库产物（`../TomatoAgent/backend/dist/tomato-agent/`）
/// 5. PATH 上的 `<name>`
///
/// 找不到返回 `None`，由调用方决定怎么降级：**不能静默不写描述符**，
/// 否则界面上连「有这个 harness，只是没装」都看不到。
pub fn resolve_harness_binary(name: &str) -> Option<PathBuf> {
    let executable = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    let env_key = format!(
        "TOMATODESK_{}_BIN",
        name.replace('-', "_").to_ascii_uppercase()
    );
    if let Some(path) = std::env::var_os(env_key) {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(directory) = exe.parent()
    {
        for candidate in [
            directory.join(name).join(&executable),
            directory.join("resources").join(name).join(&executable),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        // 三个仓库在同一个父目录下。只猜调试构建：发布包不能依赖这个布局。
        let candidates = [Path::new(env!("CARGO_MANIFEST_DIR")).parent().map(|path| {
            path.join("TomatoAgent/backend/dist")
                .join(name)
                .join(&executable)
        })];
        for candidate in candidates.into_iter().flatten() {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    super::acp::resolve_program(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::agent::{
        HarnessKind, McpInjection, ProbeStatus, ProviderEndpoint, ProviderEnv, ProviderKind,
    };

    pub(crate) fn provider(harness: HarnessKind) -> Provider {
        Provider {
            id: "p1".into(),
            kind: ProviderKind::Acp,
            harness,
            label: "测试 harness".into(),
            command: "tomato-agent.exe".into(),
            args: Vec::new(),
            cwd: "C:/sandbox".into(),
            env: vec![ProviderEnv::new("TOMATODESK_LOG_LEVEL", "info")],
            endpoint: ProviderEndpoint::Chat,
            mcp_injection: McpInjection::Acp,
            readonly: true,
            enabled: true,
            probe_status: ProbeStatus::Unknown,
            last_error: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn custom_passes_env_through() {
        let context = plan(&provider(HarnessKind::Custom), None, None, None).expect("能组装");
        assert_eq!(context.args, Vec::<String>::new());
        assert_eq!(
            context.env,
            vec![("TOMATODESK_LOG_LEVEL".to_owned(), "info".to_owned())]
        );
        assert!(context.files.is_empty());
    }

    /// 密钥写进描述符时，组装阶段就要挡住——不能指望界面上写对。
    #[test]
    fn rejects_secret_env() {
        let mut provider = provider(HarnessKind::Custom);
        provider.env = vec![ProviderEnv::new("RELAY_API_KEY", "sk-x")];
        assert!(matches!(
            plan(&provider, None, None, None),
            Err(DriverError::Invalid(_))
        ));
    }

    #[test]
    fn opencode_is_deferred() {
        let error = plan(&provider(HarnessKind::Opencode), None, None, None).unwrap_err();
        assert_eq!(error.code(), "unsupported_harness");
    }

    #[test]
    fn set_env_replaces_instead_of_duplicating() {
        let mut env = vec![("A".to_owned(), "1".to_owned())];
        set_env(&mut env, "A", "2");
        assert_eq!(env, vec![("A".to_owned(), "2".to_owned())]);
    }
}
