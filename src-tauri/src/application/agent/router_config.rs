//! 网关配置的读写闸：表单 → 本地形状校验 → 原子落盘。
//!
//! 三条约束：
//!
//! 1. **保存不依赖外部进程。** v1.0.1 起不再起 `tomato-router --check`：那是全流程
//!    唯一没有超时的 await，对端一旦不退出，界面就永远停在「保存中」。合法性改由
//!    本文件的形状校验兜住常见错误，语义错误留给网关在重载或下次启动时用原话拒绝。
//! 2. **写盘要么整份成功，要么一个字节不动。** 先写同目录临时文件再 rename。
//! 3. **外部改过的文件仍然照写，但要告诉用户。** 表单是唯一编辑器，静默拒绝比覆盖
//!    更难理解；`stale` 只用于提示，不再阻断保存。
//!
//! 密钥不进文件：表单收的密钥写 Credential Manager，配置文件里只留环境变量名。

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::infrastructure::{
    agent::router::{ProviderSection, RouterConfig},
    secrets,
};

/// 打开表单时看到的配置。`hash` 是内容指纹，保存时原样带回。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterConfigView {
    pub path: String,
    pub exists: bool,
    pub config: RouterConfig,
    /// 文件当前内容的指纹；文件不存在时为 `None`。
    pub hash: Option<String>,
    /// 已经有密钥的 provider id（只报有/没有，不回传密钥本身）。
    pub key_providers: Vec<String>,
    /// 文件存在但解析不了（用户手改坏了）。此时表单只读，保存一律拒绝，
    /// 否则「用一份空表单覆盖掉用户正在修的文件」比报错难受得多。
    pub parse_error: Option<String>,
}

/// 一次保存的结果。
///
/// `saved == false` 不是错误：现有文件解析不了、形状校验没过，都是用户能自己处理
/// 的情况，界面要把原话展示出来，而不是弹一句「操作失败」。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveOutcome {
    pub saved: bool,
    /// 文件在打开之后被别的程序改过。现在只作为提示：内容仍按表单覆盖。
    pub stale: bool,
    pub path: String,
    /// 保存成功后文件的新指纹，界面据此继续编辑而不会被判成「外部修改」。
    pub hash: Option<String>,
    /// 给用户看的一句话：已保存 / 为什么没写。
    pub message: String,
}

pub struct RouterConfigService {
    path: PathBuf,
    port: u16,
}

impl RouterConfigService {
    pub fn new(path: PathBuf, port: u16) -> Self {
        Self { path, port }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 读当前配置。文件不存在时给一份以当前端口为监听地址的空配置：
    /// 表单第一次打开就有地方填，不需要「新建文件」这一步。
    pub fn view(&self) -> Result<RouterConfigView, String> {
        if !self.path.exists() {
            return Ok(RouterConfigView {
                path: self.path.display().to_string(),
                exists: false,
                config: RouterConfig::new(self.port),
                hash: None,
                key_providers: Vec::new(),
                parse_error: None,
            });
        }
        let text = std::fs::read_to_string(&self.path)
            .map_err(|error| format!("读取 {} 失败：{error}", self.path.display()))?;
        let hash = Some(fingerprint(&text));
        let config: RouterConfig = match toml::from_str(&text) {
            Ok(config) => config,
            Err(error) => {
                // 解析失败也把视图交出去：界面要能显示错误并提供「打开文件」，
                // 直接报错会让用户连逃生口都看不到。
                return Ok(RouterConfigView {
                    path: self.path.display().to_string(),
                    exists: true,
                    config: RouterConfig::new(self.port),
                    hash,
                    key_providers: Vec::new(),
                    parse_error: Some(format!("{} 不是合法的 TOML：{error}", self.path.display())),
                });
            }
        };
        let key_providers = config
            .providers
            .iter()
            .filter(|provider| {
                secrets::get_router_provider_key(&provider.id)
                    .ok()
                    .flatten()
                    .is_some()
            })
            .map(|provider| provider.id.clone())
            .collect();
        Ok(RouterConfigView {
            path: self.path.display().to_string(),
            exists: true,
            config,
            hash,
            key_providers,
            parse_error: None,
        })
    }

    /// 保存：派生变量名 → 指纹比对（仅提示）→ 形状校验 → 原子落盘。
    ///
    /// 返回 `Err` 只表示「写盘这件事没做成」（读文件失败、IO 错误）。形状校验不通过
    /// 时返回 `saved == false` + 一句能定位到字段的话，界面据此提示，而不是弹「失败」。
    pub fn save(
        &self,
        config: &RouterConfig,
        expected_hash: Option<&str>,
    ) -> Result<SaveOutcome, String> {
        let config = self.with_derived_env(config);
        let mut stale = false;
        if self.path.exists() {
            let text = std::fs::read_to_string(&self.path)
                .map_err(|error| format!("读取 {} 失败：{error}", self.path.display()))?;
            // 文件坏了就先修文件：拿表单覆盖一份用户正在手改的内容，等于把人家的
            // 修改丢掉。这一条仍然拒绝，与「外部改过」区分开。
            if let Err(error) = toml::from_str::<RouterConfig>(&text) {
                return Ok(SaveOutcome {
                    saved: false,
                    stale: true,
                    path: self.path.display().to_string(),
                    hash: Some(fingerprint(&text)),
                    message: format!(
                        "现有配置文件不是合法的 TOML（{error}），为避免覆盖没有写入；\
                         请打开文件手工修复或删掉它再保存。"
                    ),
                });
            }
            // 外部改过不再拒绝：表单是唯一编辑器，静默失败比覆盖更难理解。
            if let Some(expected) = expected_hash
                && fingerprint(&text) != expected
            {
                stale = true;
            }
        }

        if let Some(reason) = validate_shape(&config) {
            return Ok(SaveOutcome {
                saved: false,
                stale,
                path: self.path.display().to_string(),
                hash: self.current_hash()?,
                message: reason,
            });
        }

        let toml = config.to_toml()?;
        config.write_to(&self.path)?;
        Ok(SaveOutcome {
            saved: true,
            stale,
            path: self.path.display().to_string(),
            hash: Some(fingerprint(&toml)),
            message: if stale {
                "配置已保存（覆盖了打开之后的外部修改）".into()
            } else {
                "配置已保存".into()
            },
        })
    }

    /// 存 / 迁移 / 删除 provider 密钥。
    ///
    /// `previous_id` 是这次保存前该 provider 的 id：表单里改了 id，密钥必须跟着搬，
    /// 否则凭据留在旧键下，界面显示「没有密钥」，而网关也拿不到它。
    ///
    /// `clear` 为真时删除；`key` 为空且 `clear` 为假时只做迁移，不改内容。
    pub fn save_key(
        &self,
        provider_id: &str,
        key: &str,
        previous_id: Option<&str>,
        clear: bool,
    ) -> Result<bool, String> {
        let provider_id = provider_id.trim();
        if provider_id.is_empty() {
            return Err("provider id 不能为空".into());
        }
        // 只在新旧确实不同的时候迁移：同一个 id 上「删旧再写新」会把刚存的密钥删掉。
        let previous = previous_id
            .map(str::trim)
            .filter(|previous| !previous.is_empty() && *previous != provider_id);

        if clear {
            secrets::delete_router_provider_key(provider_id)?;
            if let Some(previous) = previous {
                secrets::delete_router_provider_key(previous)?;
            }
            return Ok(false);
        }

        let key = key.trim();
        if !key.is_empty() {
            secrets::save_router_provider_key(provider_id, key)?;
            if let Some(previous) = previous {
                secrets::delete_router_provider_key(previous)?;
            }
            return Ok(true);
        }

        // 没输入新密钥：可能是「没动」，也可能是「改了 id」。旧条目有值就搬过来。
        if let Some(previous) = previous
            && let Some(carried) = secrets::get_router_provider_key(previous)?
        {
            secrets::save_router_provider_key(provider_id, &carried)?;
            secrets::delete_router_provider_key(previous)?;
            return Ok(true);
        }
        Ok(secrets::get_router_provider_key(provider_id)?.is_some())
    }

    /// 有密钥就把配置补齐到「这份密钥真的会被用上」。
    ///
    /// 两件事，都源于同一个事实：密钥只在 Router 判定「需要鉴权」时才发送。
    ///
    /// 1. `api_key_env` 为空 → 补一个派生名。注入方（`gateway::provider_keys`）
    ///    只认这个名字，缺它就是「密钥存好了却不生效」。
    /// 2. `auth.type = "none"` → 删掉。它明确写着「不鉴权」，留着的话 Router 永远
    ///    不发这个密钥，用户看到的就是上游 401 或 502——而密钥明明已经贴进去了。
    ///    贴了密钥就是想用它，以密钥为准。
    fn with_derived_env(&self, config: &RouterConfig) -> RouterConfig {
        let mut config = config.clone();
        for provider in &mut config.providers {
            let keyed = secrets::get_router_provider_key(&provider.id)
                .ok()
                .flatten()
                .is_some();
            if !keyed {
                continue;
            }
            if !provider
                .api_key_env
                .as_deref()
                .is_some_and(|name| !name.trim().is_empty())
            {
                provider.api_key_env = Some(derive_api_key_env(&provider.id));
            }
            if auth_is_none(provider) {
                provider.extra.remove("auth");
            }
        }
        config
    }

    fn current_hash(&self) -> Result<Option<String>, String> {
        if !self.path.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&self.path)
            .map_err(|error| format!("读取 {} 失败：{error}", self.path.display()))?;
        Ok(Some(fingerprint(&text)))
    }
}

/// 保存前的形状校验。
///
/// 只拦「用户改一改就能过、而且会让网关直接起不来」的错：地址没有 scheme、
/// 路由链指向不存在的 provider、模型名为空。语义规则（上游是否真的能连、密钥是否
/// 有效）不在这一层判断——那要联网，而且判断错了会把合法配置拦下。
fn validate_shape(config: &RouterConfig) -> Option<String> {
    let mut ids = std::collections::HashSet::new();
    for provider in &config.providers {
        let id = provider.id.trim();
        if id.is_empty() {
            return Some("provider id 不能为空".into());
        }
        if !ids.insert(id) {
            return Some(format!("provider id 重复：{id}"));
        }
        let url = provider.base_url.trim();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Some(format!(
                "provider「{id}」的上游地址必须以 http:// 或 https:// 开头"
            ));
        }
    }
    for route in &config.routes {
        if route.model.trim().is_empty() {
            return Some("路由的模型名不能为空（通配用 *）".into());
        }
        if route.chain.is_empty() {
            return Some(format!("路由「{}」的链是空的", route.model.trim()));
        }
        for id in &route.chain {
            if !ids.contains(id.trim()) {
                return Some(format!(
                    "路由「{}」引用了不存在的 provider：{}",
                    route.model.trim(),
                    id.trim()
                ));
            }
        }
    }
    None
}

/// `[providers.auth] type = "none"`：Router 明确声明「这个上游不要密钥」。
fn auth_is_none(provider: &ProviderSection) -> bool {
    provider
        .extra
        .get("auth")
        .and_then(|auth| auth.get("type"))
        .and_then(|kind| kind.as_str())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("none"))
}

/// `TOMATO_UPSTREAM_<ID>`：环境变量名只允许 `[A-Z0-9_]`，id 里的 `-`、`.` 一律折成下划线。
/// provider id 唯一，派生名也就唯一，不会两个 provider 抢同一个变量。
fn derive_api_key_env(provider_id: &str) -> String {
    let mut name = String::from("TOMATO_UPSTREAM_");
    for character in provider_id.trim().chars() {
        if character.is_ascii_alphanumeric() {
            name.push(character.to_ascii_uppercase());
        } else {
            name.push('_');
        }
    }
    name
}

/// 内容指纹。不是加密哈希——只用来回答「这份文件还是我打开时那份吗」，
/// 碰撞概率在这个用途下可以忽略，且不引入新依赖。
fn fingerprint(text: &str) -> String {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::agent::router::{
        ProviderSection, RouteSection, ServerSection, WireApi,
    };

    fn valid_config(port: u16) -> RouterConfig {
        let mut provider = ProviderSection::new("relay");
        provider.base_url = "http://127.0.0.1:1/v1".into();
        provider.wire_api = WireApi::Chat;
        provider.api_key_env = Some("RELAY_KEY".into());
        provider.models.insert("luna".into(), "luna".into());
        RouterConfig {
            server: ServerSection::loopback(port),
            providers: vec![provider],
            routes: vec![RouteSection {
                model: "*".into(),
                chain: vec!["relay".into()],
            }],
        }
    }

    fn service(name: &str) -> RouterConfigService {
        RouterConfigService::new(
            std::env::temp_dir()
                .join(format!("tomatodesk-router-{name}-{}", uuid::Uuid::new_v4()))
                .join("router.toml"),
            18799,
        )
    }

    /// 写凭据的用例落在真实 Windows Credential Manager 上，并行执行时 `CredWrite`
    /// 会偶发失败（实测 5 次全量跑里红 1 次，单跑必过）。这几条共用一个锁串起来；
    /// 锁只存在于测试模块，生产路径不受影响。
    fn credential_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[test]
    fn missing_file_returns_an_editable_default() {
        let service = service("missing");
        let view = service.view().expect("view");
        assert!(!view.exists);
        assert!(view.hash.is_none());
        assert_eq!(view.config.server.listen, "127.0.0.1:18799");
        assert!(view.config.providers.is_empty());
    }

    #[test]
    fn fingerprint_changes_with_content() {
        assert_ne!(fingerprint("a"), fingerprint("b"));
        assert_eq!(fingerprint("a"), fingerprint("a"));
    }

    /// 外部改过的文件仍按表单覆盖，但结果里要标出来——静默覆盖用户手改的内容，
    /// 比保存失败更难排查。
    #[test]
    fn stale_file_is_overwritten_with_a_warning() {
        let service = service("stale");
        std::fs::create_dir_all(service.path().parent().expect("parent")).expect("mkdir");
        std::fs::write(service.path(), valid_config(18799).to_toml().expect("toml")).expect("seed");
        let view = service.view().expect("view");

        // 模拟用户在编辑器里手改：加一行注释，内容指纹随之变化。
        let edited = format!(
            "{}\n# 用户手写的注释\n",
            std::fs::read_to_string(service.path()).expect("read")
        );
        std::fs::write(service.path(), &edited).expect("write");

        let outcome = service
            .save(&valid_config(18799), view.hash.as_deref())
            .expect("save should run");
        assert!(outcome.saved, "{}", outcome.message);
        assert!(outcome.stale);
        assert!(outcome.message.contains("覆盖"), "{}", outcome.message);
        assert_eq!(
            std::fs::read_to_string(service.path()).expect("read"),
            valid_config(18799).to_toml().expect("toml"),
            "文件内容必须与表单一致"
        );
    }

    /// 形状校验拦下的错误不落盘：空地址、指向不存在 provider 的路由链。
    #[test]
    fn invalid_shape_never_reaches_the_disk() {
        let service = service("invalid");

        let mut config = valid_config(18799);
        config.providers[0].base_url = String::new();
        let outcome = service.save(&config, None).expect("save should run");
        assert!(!outcome.saved, "{}", outcome.message);
        assert!(outcome.message.contains("http"), "{}", outcome.message);
        assert!(!service.path().exists(), "非法配置不能落盘");

        let mut config = valid_config(18799);
        config.routes[0].chain = vec!["ghost".into()];
        let outcome = service.save(&config, None).expect("save should run");
        assert!(!outcome.saved, "{}", outcome.message);
        assert!(outcome.message.contains("ghost"), "{}", outcome.message);
        assert!(!service.path().exists(), "非法配置不能落盘");
    }

    #[test]
    fn broken_file_is_shown_but_never_overwritten() {
        let service = service("broken");
        std::fs::create_dir_all(service.path().parent().expect("parent")).expect("mkdir");
        std::fs::write(service.path(), "这不是 TOML").expect("write");

        let view = service.view().expect("view should not fail");
        assert!(view.parse_error.is_some(), "要能把错误显示出来");
        assert!(view.hash.is_some(), "仍然要能识别外部改动");

        let outcome = service
            .save(&valid_config(18799), view.hash.as_deref())
            .expect("save should run");
        assert!(!outcome.saved);
        assert_eq!(
            std::fs::read_to_string(service.path()).expect("read"),
            "这不是 TOML",
            "坏文件不能被表单覆盖"
        );
    }

    #[test]
    fn valid_config_is_written_and_the_hash_is_current() {
        let service = service("valid");
        let outcome = service
            .save(&valid_config(18799), None)
            .expect("save should run");
        assert!(outcome.saved, "{}", outcome.message);
        assert!(service.path().exists());

        let view = service.view().expect("view");
        assert_eq!(view.hash, outcome.hash, "保存后不该被自己判成外部修改");
        assert_eq!(view.config.providers[0].id, "relay");
    }

    #[test]
    fn blank_key_deletes_instead_of_storing_an_empty_string() {
        // 不碰真实 Credential Manager 里的既有条目：用一个不会与真实 provider 重名的 id。
        let service = service("keys");
        assert!(
            !service
                .save_key("test-blank-key", "   ", None, true)
                .expect("save")
        );
    }

    /// 无鉴权 provider 保存后 `auth` 段要原样写回。
    ///
    /// 这是 `[providers.auth] type = "none"` 的真实场景：少这一段，Router 会把
    /// provider 当成「要求密钥」，请求阶段失败，界面上只剩一句上游 502。
    #[test]
    fn a_keyless_provider_keeps_its_auth_section() {
        let service = service("auth-none");
        let text = r#"
[server]
listen = "127.0.0.1:18799"

[[providers]]
id = "test-probe-no-key"
name = "无鉴权上游"
base_url = "http://127.0.0.1:9/v1"

[providers.auth]
type = "none"

[providers.models]
"probe-model" = "probe-model"

[[routes]]
model = "*"
chain = ["test-probe-no-key"]
"#;
        let config: RouterConfig = toml::from_str(text).expect("解析");
        let outcome = service.save(&config, None).expect("save should run");
        assert!(outcome.saved, "{}", outcome.message);
        let written = std::fs::read_to_string(service.path()).expect("read");
        assert!(written.contains("[providers.auth]"), "{written}");
        assert!(written.contains("none"), "{written}");
    }

    #[test]
    fn derived_env_names_are_uppercase_and_safe() {
        assert_eq!(derive_api_key_env("relay"), "TOMATO_UPSTREAM_RELAY");
        assert_eq!(
            derive_api_key_env("openai-4.main"),
            "TOMATO_UPSTREAM_OPENAI_4_MAIN"
        );
        assert_ne!(derive_api_key_env("a"), derive_api_key_env("b"));
    }

    /// 没密钥就不该编一个变量名出来：无鉴权 provider 一直是合法的。
    #[test]
    fn providers_without_a_key_keep_no_env_name() {
        let service = service("derive-none");
        let mut provider = ProviderSection::new("test-derive-none");
        provider.base_url = "http://127.0.0.1:1/v1".into();
        let config = RouterConfig {
            server: ServerSection::loopback(18799),
            providers: vec![provider],
            routes: vec![RouteSection {
                model: "*".into(),
                chain: vec!["test-derive-none".into()],
            }],
        };
        let derived = service.with_derived_env(&config);
        assert!(derived.providers[0].api_key_env.is_none());
    }

    /// 已有变量名不许被覆盖：用户手工写的名字和凭据条目是配对的。
    #[test]
    fn an_existing_env_name_is_left_alone() {
        let service = service("derive-keep");
        let config = valid_config(18799);
        let derived = service.with_derived_env(&config);
        assert_eq!(
            derived.providers[0].api_key_env.as_deref(),
            Some("RELAY_KEY")
        );
    }

    /// 有密钥却缺变量名 = 密钥存了但不生效：保存时补一个派生名兜住。
    #[test]
    fn a_stored_key_gets_a_derived_env_name() {
        let _guard = credential_guard();
        let service = service("derive-key");
        let id = "test-derive-with-key";
        if secrets::save_router_provider_key(id, "secret").is_err() {
            return;
        }
        let mut provider = ProviderSection::new(id);
        provider.base_url = "http://127.0.0.1:1/v1".into();
        let config = RouterConfig {
            server: ServerSection::loopback(18799),
            providers: vec![provider],
            routes: vec![RouteSection {
                model: "*".into(),
                chain: vec![id.into()],
            }],
        };
        let derived = service.with_derived_env(&config);
        assert_eq!(
            derived.providers[0].api_key_env.as_deref(),
            Some("TOMATO_UPSTREAM_TEST_DERIVE_WITH_KEY")
        );
        let _ = secrets::delete_router_provider_key(id);
    }

    /// 有密钥却写着 `auth.type = "none"` 时，`none` 必须让位：
    /// 留着它，Router 不会发送这份密钥，用户贴了密钥却还是 401。
    #[test]
    fn a_keyed_provider_loses_auth_none() {
        let _guard = credential_guard();
        let service = service("auth-none-keyed");
        let id = "test-auth-none-keyed";
        if secrets::save_router_provider_key(id, "secret").is_err() {
            return;
        }
        let text = format!(
            r#"
[server]
listen = "127.0.0.1:18799"

[[providers]]
id = "{id}"
base_url = "https://relay.example.com/v1"

[providers.auth]
type = "none"
"#
        );
        let config: RouterConfig = toml::from_str(&text).expect("parse");
        let derived = service.with_derived_env(&config);
        assert!(
            !derived.providers[0].extra.contains_key("auth"),
            "有密钥时 auth.type = none 要删掉：{:?}",
            derived.providers[0].extra
        );
        assert_eq!(
            derived.providers[0].api_key_env.as_deref(),
            Some("TOMATO_UPSTREAM_TEST_AUTH_NONE_KEYED")
        );
        let _ = secrets::delete_router_provider_key(id);
    }

    /// 没有密钥时一个字都不动：`auth.type = "none"` 是用户自己写的合法声明。
    #[test]
    fn a_keyless_provider_keeps_auth_none() {
        let service = service("auth-none-keyless");
        let text = r#"
[server]
listen = "127.0.0.1:18799"

[[providers]]
id = "test-auth-none-keyless"
base_url = "http://127.0.0.1:9/v1"

[providers.auth]
type = "none"
"#;
        let config: RouterConfig = toml::from_str(text).expect("parse");
        let derived = service.with_derived_env(&config);
        assert!(derived.providers[0].extra.contains_key("auth"));
        assert!(derived.providers[0].api_key_env.is_none());
    }

    /// 改名后凭据必须跟着走：留在旧 id 上等同于「界面上没有密钥」。
    ///
    /// 会碰真实 Credential Manager，但只用 `test-` 前缀的条目并在结尾清掉；
    /// 容器里没有凭据服务时直接跳过。
    #[test]
    fn renaming_a_provider_carries_its_key() {
        let _guard = credential_guard();
        let service = service("rename");
        let (from, to) = ("test-rename-from", "test-rename-to");
        if secrets::save_router_provider_key(from, "secret").is_err() {
            return;
        }
        assert!(
            service
                .save_key(to, "", Some(from), false)
                .expect("migrate should run")
        );
        assert_eq!(
            secrets::get_router_provider_key(to)
                .expect("get")
                .as_deref(),
            Some("secret")
        );
        assert!(
            secrets::get_router_provider_key(from)
                .expect("get")
                .is_none(),
            "旧条目要清掉，否则改名会在凭据里留垃圾"
        );
        let _ = secrets::delete_router_provider_key(to);
    }

    /// `previousId == providerId` 时不能「先删旧再写」——那会把刚存的密钥删掉。
    #[test]
    fn saving_on_the_same_id_keeps_the_key() {
        let _guard = credential_guard();
        let service = service("same-id");
        let id = "test-same-id";
        if secrets::save_router_provider_key(id, "secret").is_err() {
            return;
        }
        assert!(
            service
                .save_key(id, "", Some(id), false)
                .expect("save should run")
        );
        assert_eq!(
            secrets::get_router_provider_key(id)
                .expect("get")
                .as_deref(),
            Some("secret")
        );
        let _ = secrets::delete_router_provider_key(id);
    }
}
