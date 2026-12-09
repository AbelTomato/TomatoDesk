//! `router.toml` 投影：Desk 侧数据结构 → Router 配置。
//!
//! v1.0.1 起，保存不再起 `tomato-router --check` 子进程：那条链路是全流程唯一
//! 没有超时的 await，一旦对端不退出，界面就永远停在「保存中」。配置合法性改由
//! 调用方做「形状校验」（见 `application::agent::router_config`），写盘只做序列化
//! 与原子替换。语义层面的错误留给网关自己——它会在 `/admin/reload` 或下次启动时
//! 用一句能看懂的话拒绝，而不是在保存按钮上无声卡住。

use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};

/// 上游协议。三者对应 Router 的三条适配路径，投影时必须显式写出。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireApi {
    Responses,
    /// Desk 的两个 harness（OpenCode / TomatoAgent）都走这个。
    #[default]
    Chat,
    Messages,
}

impl WireApi {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::Chat => "chat",
            Self::Messages => "messages",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerSection {
    pub listen: String,
    #[serde(default)]
    pub require_auth: bool,
    /// 值是环境变量占位（`${VAR}`），Router 自己解析；这里不存明文。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub api_keys: Vec<String>,
    #[serde(default = "default_shutdown_grace_ms")]
    pub shutdown_grace_ms: u64,
}

impl ServerSection {
    pub fn loopback(port: u16) -> Self {
        Self {
            listen: format!("127.0.0.1:{port}"),
            require_auth: false,
            api_keys: Vec::new(),
            shutdown_grace_ms: default_shutdown_grace_ms(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderSection {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub base_url: String,
    #[serde(default)]
    pub wire_api: WireApi,
    /// 只写变量名。值在 spawn 时注入子进程环境（规范 §5.7：密钥不进配置文件）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    /// 客户端模型名 → 上游模型名。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, String>,
    #[serde(default = "default_max_concurrency")]
    pub max_concurrency: usize,
    #[serde(default)]
    pub max_queue: usize,
    #[serde(default = "default_queue_timeout_ms")]
    pub queue_timeout_ms: u64,
    #[serde(default = "default_cooldown_ms")]
    pub cooldown_ms: u64,
    #[serde(default = "default_failure_threshold")]
    pub failure_threshold: u32,
    /// Desk 不认识的字段（`auth` / `headers` / `query` / `compat` / `api_key`…）原样透传。
    ///
    /// 不这么做，保存一次就会把它们整段抹掉。最要命的是 `auth`：Router 的
    /// `has_auth()` 在整段缺失时默认 `true`，无鉴权 provider 会变成
    /// 「要求密钥却没给」，请求阶段直接失败——而用户看到的只是「上游 502」。
    #[serde(flatten)]
    pub extra: BTreeMap<String, toml::Value>,
}

impl ProviderSection {
    /// 表单新建一行的初值：默认值与 Router 的 `Default` 保持一致，
    /// 这样「不填」和「填默认值」生成的文件一样，不会出现无意义的 diff。
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            name: Some(id.clone()),
            id,
            base_url: String::new(),
            wire_api: WireApi::default(),
            api_key_env: None,
            models: BTreeMap::new(),
            max_concurrency: default_max_concurrency(),
            max_queue: 0,
            queue_timeout_ms: default_queue_timeout_ms(),
            cooldown_ms: default_cooldown_ms(),
            failure_threshold: default_failure_threshold(),
            extra: BTreeMap::new(),
        }
    }
}

/// 严格优先级链：`chain` 的顺序就是尝试顺序，不做任意图（规范 §5.4）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteSection {
    pub model: String,
    pub chain: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouterConfig {
    pub server: ServerSection,
    #[serde(default)]
    pub providers: Vec<ProviderSection>,
    #[serde(default)]
    pub routes: Vec<RouteSection>,
}

impl RouterConfig {
    pub fn new(port: u16) -> Self {
        Self {
            server: ServerSection::loopback(port),
            providers: Vec::new(),
            routes: Vec::new(),
        }
    }

    /// 读回已经落盘的配置。读不到或解析失败都返回 `Err`——托管时不能靠猜。
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        toml::from_str(&text).map_err(|error| format!("解析 {} 失败：{error}", path.display()))
    }

    /// 序列化成 `router.toml`。`toml` 会把 `providers` / `routes` 输出成
    /// `[[providers]]` / `[[routes]]`，与 Router 的配置模型一致。
    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string_pretty(self).map_err(|error| format!("生成 router.toml 失败：{error}"))
    }

    /// 需要注入子进程环境的变量名，去重后返回。
    ///
    /// 只返回名字：值来自 Credential Manager，由 spawn 时按名字取。
    pub fn api_key_env_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for provider in &self.providers {
            if let Some(name) = provider.api_key_env.as_deref()
                && !name.trim().is_empty()
                && !names.iter().any(|existing| existing == name)
            {
                names.push(name.to_owned());
            }
        }
        names
    }

    /// 落盘：先写同目录临时文件再 rename，避免写到一半被 Router 读到半个文件。
    pub fn write_to(&self, path: &Path) -> Result<(), String> {
        let toml = self.to_toml()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("创建配置目录失败：{error}"))?;
        }
        let temporary = path.with_extension("toml.tmp");
        std::fs::write(&temporary, toml).map_err(|error| format!("写入临时配置失败：{error}"))?;
        std::fs::rename(&temporary, path).map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            format!("替换配置文件失败：{error}")
        })
    }
}

fn default_shutdown_grace_ms() -> u64 {
    10_000
}

fn default_max_concurrency() -> usize {
    4
}

fn default_queue_timeout_ms() -> u64 {
    800
}

fn default_cooldown_ms() -> u64 {
    30_000
}

fn default_failure_threshold() -> u32 {
    3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> RouterConfig {
        let mut provider = ProviderSection::new("relay");
        provider.base_url = "https://relay.example.com/v1".into();
        provider.wire_api = WireApi::Chat;
        provider.api_key_env = Some("RELAY_KEY".into());
        provider
            .models
            .insert("gpt-6-luna".into(), "gpt-6-luna".into());
        RouterConfig {
            server: ServerSection::loopback(8787),
            providers: vec![provider],
            routes: vec![RouteSection {
                model: "*".into(),
                chain: vec!["relay".into()],
            }],
        }
    }

    #[test]
    fn projection_round_trips_through_toml() {
        let config = sample();
        let toml = config.to_toml().expect("生成 TOML");
        let parsed: RouterConfig = toml::from_str(&toml).expect("读回 TOML");
        assert_eq!(parsed, config);
    }

    /// 保存一次不能把 Desk 不认识的字段抹掉。
    ///
    /// 真实案例：`[providers.auth] type = "none"` 的路由被表单保存后 auth 整段
    /// 消失，Router 的 `has_auth()` 于是默认成 `true`，无鉴权上游变成「要求密钥
    /// 却没给」，请求阶段失败，而界面只能看到上游 502。
    #[test]
    fn unknown_provider_fields_survive_a_round_trip() {
        let text = r#"
[server]
listen = "127.0.0.1:8787"

[[providers]]
id = "probe"
base_url = "http://127.0.0.1:9/v1"
headers = { "X-Trace" = "1" }

[providers.auth]
type = "none"

[providers.models]
"*" = "gpt-6-luna"

[[routes]]
model = "*"
chain = ["probe"]
"#;
        let config: RouterConfig = toml::from_str(text).expect("解析");
        assert!(
            config.providers[0].extra.contains_key("auth"),
            "auth 段要进 extra：{:?}",
            config.providers[0].extra
        );

        let written = config.to_toml().expect("序列化");
        let parsed: RouterConfig = toml::from_str(&written).expect("再解析");
        assert_eq!(
            parsed.providers[0].extra, config.providers[0].extra,
            "往返之后未知字段必须一字不差：{written}"
        );
        assert!(
            written.contains("auth") && written.contains("none"),
            "auth 段要写回文件：{written}"
        );
        assert!(parsed.providers[0].models.contains_key("*"));
    }

    #[test]
    fn providers_and_routes_become_array_of_tables() {
        // Router 的配置模型是 `[[providers]]`，写成 `[providers]` 会解析成表而不是数组。
        let toml = sample().to_toml().expect("生成 TOML");
        assert!(toml.contains("[[providers]]"), "实际输出：\n{toml}");
        assert!(toml.contains("[[routes]]"), "实际输出：\n{toml}");
        assert!(toml.contains("wire_api = \"chat\""), "实际输出：\n{toml}");
    }

    #[test]
    fn key_values_are_never_written_to_the_file() {
        // 规范 §5.7：配置文件里只有变量名，值在 spawn 时注入。
        let toml = sample().to_toml().expect("生成 TOML");
        assert!(toml.contains("api_key_env = \"RELAY_KEY\""));
        assert!(!toml.contains("sk-"));
    }

    #[test]
    fn env_names_are_deduplicated() {
        let mut config = sample();
        let mut second = ProviderSection::new("backup");
        second.api_key_env = Some("RELAY_KEY".into());
        config.providers.push(second);
        assert_eq!(config.api_key_env_names(), vec!["RELAY_KEY"]);
    }

    #[test]
    fn blank_env_names_are_ignored() {
        let mut config = sample();
        config.providers[0].api_key_env = Some("   ".into());
        assert!(config.api_key_env_names().is_empty());
    }
}
