use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// harness 描述符的传输族。v1.0.0 只实现 `acp`；`cli_stdout` 留作降级兜底。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Acp,
    CliStdout,
}

impl ProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Acp => "acp",
            Self::CliStdout => "cli_stdout",
        }
    }
}

impl FromStr for ProviderKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "acp" => Ok(Self::Acp),
            "cli_stdout" => Ok(Self::CliStdout),
            _ => Err(format!("unknown provider kind: {value}")),
        }
    }
}

/// harness 需要的网关入口。Desk 不碰上游协议，这里只是「告诉 Router 用哪条入口」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderEndpoint {
    Responses,
    Chat,
}

impl ProviderEndpoint {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::Chat => "chat",
        }
    }
}

impl FromStr for ProviderEndpoint {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "responses" => Ok(Self::Responses),
            "chat" => Ok(Self::Chat),
            _ => Err(format!("unknown provider endpoint: {value}")),
        }
    }
}

/// MCP 注入方式：`acp` 走 `session/new`，`config` 写进 harness 自己的配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpInjection {
    Acp,
    Config,
}

impl McpInjection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Acp => "acp",
            Self::Config => "config",
        }
    }
}

impl FromStr for McpInjection {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "acp" => Ok(Self::Acp),
            "config" => Ok(Self::Config),
            _ => Err(format!("unknown mcp injection: {value}")),
        }
    }
}

/// 具体是哪种 harness。决定启动上下文（环境变量、参数、配置文件）怎么组装。
///
/// 与 `ProviderKind` 分开：`kind` 是传输族（acp / cli_stdout），换 harness 时恒为 acp；
/// 这个才是「需要哪几个环境变量、参数怎么排」的判据。分派只在 `drivers/` 里做，
/// 上层看到它也不该按它分支。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HarnessKind {
    TomatoAgent,
    Codex,
    Opencode,
    /// 任意 ACP harness：只透传描述符里的 env，不做投影。
    #[default]
    Custom,
}

impl HarnessKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TomatoAgent => "tomato_agent",
            Self::Codex => "codex",
            Self::Opencode => "opencode",
            Self::Custom => "custom",
        }
    }

    /// 没指定 harness 时的默认挑选优先级：数字小的优先。
    ///
    /// 为什么需要这个：库里可能同时躺着 `tomato-agent`、`codex` 与 fixtures 写进去的
    /// `fake`。只按「第一个 enabled」挑，很可能挑中假 agent——界面上表现成
    /// 「能聊天但一个工具都没有」，比直接报错更难排查。
    pub fn priority(self) -> u8 {
        match self {
            Self::TomatoAgent => 0,
            Self::Codex => 1,
            Self::Opencode => 2,
            Self::Custom => 3,
        }
    }
}

impl FromStr for HarnessKind {
    type Err = String;

    /// 未知值一律降级为 `custom`，不报错：旧版本写入的新 harness 名字不该让
    /// 降级安装读不出描述符。
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(match value {
            "tomato_agent" => Self::TomatoAgent,
            "codex" => Self::Codex,
            "opencode" => Self::Opencode,
            _ => Self::Custom,
        })
    }
}

/// 描述符里携带的一个非密环境变量。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderEnv {
    pub name: String,
    pub value: String,
}

impl ProviderEnv {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// 一入库就不该出现的变量名后缀：密钥只能走凭据存储。
const SECRET_SUFFIXES: [&str; 4] = ["_KEY", "_TOKEN", "_SECRET", "_PASSWORD"];
/// 名字本身就是密钥的整名匹配（例如只写 `TOKEN`）。
const SECRET_NAMES: [&str; 4] = ["KEY", "TOKEN", "SECRET", "PASSWORD"];
/// 一眼像密钥的值：长且无空白。长度上限放进判断里，正常路径不会命中。
const SECRET_VALUE_MIN_CHARS: usize = 256;

/// 探测结果。三种「不可用」必须分开：`Missing` 是命令找不到、`NotInstalled` 是包还没
/// 下载、`Failed` 是装了但起不来——给用户的动作完全不同（填路径 / 联网准备 / 查配置）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStatus {
    Unknown,
    Ok,
    /// 命令本身找不到：路径写错，或者机器上没装。
    Missing,
    /// 命令在，但它要拉的东西还没下载（npx 首次运行）：联网准备一次即可。
    NotInstalled,
    Failed,
}

impl ProbeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Ok => "ok",
            Self::Missing => "missing",
            Self::NotInstalled => "not_installed",
            Self::Failed => "failed",
        }
    }
}

impl FromStr for ProbeStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "unknown" => Ok(Self::Unknown),
            "ok" => Ok(Self::Ok),
            "missing" => Ok(Self::Missing),
            "not_installed" => Ok(Self::NotInstalled),
            "failed" => Ok(Self::Failed),
            _ => Err(format!("unknown probe status: {value}")),
        }
    }
}

/// 一个 harness = 一份描述符，不含任何密钥。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub kind: ProviderKind,
    /// 具体 harness，决定驱动层怎么组装启动上下文。
    #[serde(default)]
    pub harness: HarnessKind,
    pub label: String,
    pub command: String,
    /// 以 JSON 数组存库：参数形态随 harness 变化，不值得为它建列。
    pub args: Vec<String>,
    /// 空沙箱目录；绝不指向仓库。
    pub cwd: String,
    /// 非密环境变量。密钥只走凭据存储，`validate()` 会拒绝。
    #[serde(default)]
    pub env: Vec<ProviderEnv>,
    pub endpoint: ProviderEndpoint,
    pub mcp_injection: McpInjection,
    pub readonly: bool,
    pub enabled: bool,
    pub probe_status: ProbeStatus,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl Provider {
    /// 入库前的形状与安全校验。返回 `Err` 表示这条描述符不该被写进库。
    ///
    /// 唯一一条硬规则是「密钥不准进描述符」：`tomatodesk.sqlite3` 是用户能直接打开的
    /// 文件，明文 token 一旦落库就等于写在桌面上。
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() {
            return Err("描述符 id 不能为空".into());
        }
        if self.command.trim().is_empty() {
            return Err("harness 命令不能为空".into());
        }
        if self.cwd.trim().is_empty() {
            return Err("沙箱目录不能为空".into());
        }
        for env in &self.env {
            validate_env(env)?;
        }
        Ok(())
    }
}

fn validate_env(env: &ProviderEnv) -> Result<(), String> {
    let name = env.name.trim();
    if name.is_empty() {
        return Err("环境变量名不能为空".into());
    }
    if !name.chars().enumerate().all(|(index, ch)| match ch {
        'A'..='Z' | 'a'..='z' | '_' => true,
        '0'..='9' => index > 0,
        _ => false,
    }) {
        return Err(format!("环境变量名不合法：{name}"));
    }
    let upper = name.to_ascii_uppercase();
    if SECRET_NAMES.contains(&upper.as_str())
        || SECRET_SUFFIXES.iter().any(|suffix| upper.ends_with(suffix))
    {
        return Err(format!(
            "{name} 看起来是密钥：密钥不能存进描述符，请走凭据存储"
        ));
    }
    if env.value.chars().any(char::is_control) {
        return Err(format!("{name} 的值含控制字符"));
    }
    if env.value.chars().count() > SECRET_VALUE_MIN_CHARS
        && !env.value.chars().any(char::is_whitespace)
    {
        return Err(format!(
            "{name} 的值像一段密钥（超长且无空白）：密钥不能存进描述符，请走凭据存储"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(env: Vec<ProviderEnv>) -> Provider {
        Provider {
            id: "tomato-agent".into(),
            kind: ProviderKind::Acp,
            harness: HarnessKind::TomatoAgent,
            label: "TomatoAgent".into(),
            command: "tomato-agent.exe".into(),
            args: vec!["acp".into()],
            cwd: "C:/sandbox".into(),
            env,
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
    fn harness_kind_round_trips() {
        for kind in [
            HarnessKind::TomatoAgent,
            HarnessKind::Codex,
            HarnessKind::Opencode,
            HarnessKind::Custom,
        ] {
            assert_eq!(kind.as_str().parse::<HarnessKind>(), Ok(kind));
        }
    }

    /// 旧库升上来、或降级安装读到新名字时，不能因为不认识就报错。
    #[test]
    fn unknown_harness_falls_back_to_custom() {
        assert_eq!("gemini_cli".parse::<HarnessKind>(), Ok(HarnessKind::Custom));
        assert_eq!("".parse::<HarnessKind>(), Ok(HarnessKind::Custom));
    }

    #[test]
    fn validate_accepts_plain_env() {
        let provider = provider(vec![ProviderEnv::new("TOMATODESK_LOG_LEVEL", "info")]);
        assert!(provider.validate().is_ok());
    }

    /// 四条拒绝路径：密钥后缀、空名、非法字符、超长无空白的值。
    #[test]
    fn validate_rejects_secrets_and_bad_names() {
        let secret = provider(vec![ProviderEnv::new("RELAY_API_KEY", "sk-xxx")]);
        assert!(secret.validate().unwrap_err().contains("凭据存储"));

        let empty = provider(vec![ProviderEnv::new("", "x")]);
        assert!(empty.validate().unwrap_err().contains("不能为空"));

        let bad_name = provider(vec![ProviderEnv::new("1BAD-NAME", "x")]);
        assert!(bad_name.validate().unwrap_err().contains("不合法"));

        let blob = provider(vec![ProviderEnv::new("TOMATODESK_NOTE", "a".repeat(300))]);
        assert!(blob.validate().unwrap_err().contains("凭据存储"));
    }

    /// 名字本身是密钥也算命中，不能只认后缀。
    #[test]
    fn validate_rejects_bare_token_name() {
        let provider = provider(vec![ProviderEnv::new("TOKEN", "abc")]);
        assert!(provider.validate().is_err());
    }

    #[test]
    fn validate_rejects_empty_command_and_cwd() {
        let mut provider = provider(Vec::new());
        provider.command = "  ".into();
        assert!(provider.validate().unwrap_err().contains("命令"));
        provider.command = "tomato-agent.exe".into();
        provider.cwd = String::new();
        assert!(provider.validate().unwrap_err().contains("沙箱"));
    }
}
