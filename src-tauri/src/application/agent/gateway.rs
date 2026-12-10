//! 网关运行时：决定这一轮是「托管」还是「附着」，并记住哪个实例是自己拉起来的。
//!
//! 规范 §5.3 的两条约束在这里落地：
//!
//! 1. **配置真源随模式走。** 托管时 `router.toml` 归 Desk 写；附着时归用户。
//!    所以附着路径只读不写——改了也不会生效，不如不让改。
//! 2. **托管实例不随 Desk 退出。** 这里不实现 Drop 里 kill；停止只有显式
//!    `stop()` 一条路（设置页的「停止网关」）。
//!
//! 判定顺序固定为：探测 → 能用就附着 → 端口空着且已有配置才托管 →
//! 端口被别人占着则退随机端口并提示 Desktop 需改配置。

use std::{
    net::TcpListener,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Serialize;
use tokio::sync::Mutex;

use crate::infrastructure::{
    agent::{
        endpoint::GatewayEndpoint,
        router::{
            self, ManagedRouter, ProviderHealth, RouterConfig, RouterMode, RouterStatus,
            SpawnFailure,
        },
    },
    secrets,
};

/// 启动（含探测、spawn、就绪等待）的总预算。超过就当作「没起来」返回，
/// 绝不让界面停在无结论的状态。
const ENSURE_TIMEOUT: Duration = Duration::from_secs(15);
/// 重载的总预算。失败会升级成「停掉再重启」，那一段自己还有 10 秒就绪等待；
/// 6 秒足够覆盖 `/admin/reload` 的正常耗时，超时后由调用方决定怎么提示。
const RELOAD_TIMEOUT: Duration = Duration::from_secs(6);

/// 这个实例是谁的。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GatewaySource {
    /// Desk 自己拉起来的。
    Managed,
    /// 端口上本来就有，Desk 只是接上去。
    Attached,
    /// 没有可用实例。
    None,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayReport {
    pub status: RouterStatus,
    pub source: GatewaySource,
    /// 附着模式下这是唯一能看到上游状态的窗口；托管模式下与 `/admin/status` 一致。
    pub providers: Vec<ProviderHealth>,
    /// 退到了非 8787 端口：Codex Desktop 需要改配置才能共用这个实例。
    pub desktop_needs_config: bool,
}

/// 一次重载的结论。`reloaded == false` 表示「没有可用的网关在读这份配置」，
/// 界面据此决定要不要顺手 `ensure` 一次；失败原因放在 `message` 里。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadOutcome {
    pub reloaded: bool,
    pub message: String,
}

impl ReloadOutcome {
    fn done(message: impl Into<String>) -> Self {
        Self {
            reloaded: true,
            message: message.into(),
        }
    }

    fn skipped(message: impl Into<String>) -> Self {
        Self {
            reloaded: false,
            message: message.into(),
        }
    }
}

struct State {
    port: u16,
    managed: Option<ManagedRouter>,
    desktop_needs_config: bool,
}

pub struct GatewayRuntime {
    preferred_port: u16,
    config_path: PathBuf,
    token: Option<String>,
    state: Mutex<State>,
}

impl GatewayRuntime {
    /// `token` 是附着到开了 `require_auth` 的实例时用的本地令牌；与上游密钥无关。
    pub fn new(preferred_port: u16, config_path: PathBuf, token: Option<String>) -> Self {
        Self {
            preferred_port,
            config_path,
            token,
            state: Mutex::new(State {
                port: preferred_port,
                managed: None,
                desktop_needs_config: false,
            }),
        }
    }

    pub fn preferred_port(&self) -> u16 {
        self.preferred_port
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    /// 只读探测当前实例。不 spawn、不改配置——页面刷新走这条。
    pub async fn status(&self) -> GatewayReport {
        let state = self.state.lock().await;
        let token = self.token.as_deref();
        let status = router::probe(state.port, token).await;
        let providers = if status.is_usable() {
            router::read_providers(state.port, token).await
        } else {
            Vec::new()
        };
        GatewayReport {
            source: self.source_of(&state, &status),
            status,
            providers,
            desktop_needs_config: state.desktop_needs_config,
        }
    }

    /// 保证有一个可用的网关：能用就附着，不能用就按需拉起。
    ///
    /// 没有配置文件时**不拉起**：首次使用必须先录 provider（地址、密钥、模型映射），
    /// 空配置的 Router 起来也只会 503，反而让人以为「网关坏了」。
    ///
    /// 整体有 15 秒预算：探测 + spawn + 10 秒就绪等待串起来，慢磁盘或杀软扫描时
    /// 可能超过调用方愿意等的时长；超时返回一条能显示的结论，而不是悬挂。
    pub async fn ensure(&self) -> GatewayReport {
        match tokio::time::timeout(ENSURE_TIMEOUT, self.ensure_inner()).await {
            Ok(report) => report,
            Err(_) => GatewayReport {
                source: GatewaySource::None,
                status: RouterStatus::unavailable(
                    self.preferred_port,
                    "网关启动超时（15 秒）：请点「启动网关」重试，或检查端口是否被占用",
                ),
                providers: Vec::new(),
                desktop_needs_config: false,
            },
        }
    }

    async fn ensure_inner(&self) -> GatewayReport {
        let mut state = self.state.lock().await;
        let token = self.token.as_deref();

        // 自己拉起的实例还活着：直接探测，不重复 spawn。
        if let Some(managed) = state.managed.as_mut() {
            if managed.is_running() {
                let port = state.port;
                let status = router::probe(port, token).await;
                let providers = router::read_providers(port, token).await;
                return GatewayReport {
                    source: GatewaySource::Managed,
                    status,
                    providers,
                    desktop_needs_config: state.desktop_needs_config,
                };
            }
            // 进程没了（用户手动停了、崩溃了）：清理后重新走一遍判定。
            state.managed = None;
        }

        let first = router::probe(state.port, token).await;
        match first.mode {
            RouterMode::Ready | RouterMode::TooOld | RouterMode::TokenRequired => {
                let providers = if first.is_usable() {
                    router::read_providers(state.port, token).await
                } else {
                    Vec::new()
                };
                return GatewayReport {
                    source: GatewaySource::Attached,
                    status: first,
                    providers,
                    desktop_needs_config: state.desktop_needs_config,
                };
            }
            RouterMode::Absent | RouterMode::Foreign => {}
        }

        let Some(config) = self.load_config() else {
            let mut status = first;
            status.detail = Some(format!(
                "尚未配置网关：请先在设置里录入上游 provider（地址、密钥、模型映射）。配置文件应在 {}",
                self.config_path.display()
            ));
            return GatewayReport {
                source: GatewaySource::None,
                status,
                providers: Vec::new(),
                desktop_needs_config: false,
            };
        };

        // 端口被非 Router 占用：退随机端口。Codex Desktop 写死 8787，所以要明说。
        let port = if first.mode == RouterMode::Foreign {
            match free_port() {
                Some(port) => port,
                None => {
                    return GatewayReport {
                        source: GatewaySource::None,
                        status: first,
                        providers: Vec::new(),
                        desktop_needs_config: false,
                    };
                }
            }
        } else {
            state.port
        };

        match self.spawn_at(port, &config).await {
            Ok(managed) => {
                state.managed = Some(managed);
                state.port = port;
                state.desktop_needs_config = port != self.preferred_port;
                let status = router::probe(port, token).await;
                let providers = router::read_providers(port, token).await;
                GatewayReport {
                    source: GatewaySource::Managed,
                    status,
                    providers,
                    desktop_needs_config: state.desktop_needs_config,
                }
            }
            Err(error) => {
                let mut status = first;
                status.detail = Some(error);
                GatewayReport {
                    source: GatewaySource::None,
                    status,
                    providers: Vec::new(),
                    desktop_needs_config: false,
                }
            }
        }
    }

    /// 让运行中的实例重新读配置。保存落盘后调用。
    ///
    /// 没有可用实例时 `reloaded == false`：先改配置、再点「启动网关」也是正常顺序，
    /// 不该把它当成保存失败。重载失败同样返回 `false`，原因在 `message` 里——
    /// 文件已经落盘了。整体 6 秒封顶，超时也只影响提示。
    pub async fn reload(&self) -> ReloadOutcome {
        match tokio::time::timeout(RELOAD_TIMEOUT, self.reload_inner()).await {
            Ok(outcome) => outcome,
            Err(_) => ReloadOutcome::skipped("网关重载超时：配置已保存，下次启动会读取新配置"),
        }
    }

    async fn reload_inner(&self) -> ReloadOutcome {
        // 只在取端口时持锁：重载失败可能升级成重启，重启要重新拿锁。
        let port = {
            let state = self.state.lock().await;
            state.port
        };
        let token = self.token.as_deref();
        let status = router::probe(port, token).await;
        if !status.is_usable() {
            return ReloadOutcome::skipped("网关未运行：配置已保存，启动网关后生效");
        }
        match router::admin_reload(port, token).await {
            Ok(()) => ReloadOutcome::done("网关已重新加载配置"),
            Err(error) => self.restart_after_reload_failure(error).await,
        }
    }

    /// `/admin/reload` 失败时，自己拉起的实例必须重建。
    ///
    /// 上游密钥只在 spawn 时通过环境变量注入，`/admin/reload` 拿不到新变量：
    /// 新增 provider、改 `api_key_env`、第一次填密钥之后，Router 的
    /// `Runtime::build` 会直接以「变量缺失」拒绝重载。这时候只提示「重载失败」，
    /// 界面看着像保存成功，流量却还打在旧 runtime 上——用户看到的是「上游 502」，
    /// 而中转站一条请求都没有。所以托管路径必须重启，附着路径只能提示。
    async fn restart_after_reload_failure(&self, error: String) -> ReloadOutcome {
        let managed = {
            let mut state = self.state.lock().await;
            state
                .managed
                .as_mut()
                .is_some_and(ManagedRouter::is_running)
        };
        if !managed {
            return ReloadOutcome::skipped(format!("配置已保存，但网关重载失败：{error}"));
        }
        self.stop().await;
        let report = self.ensure().await;
        match report.source {
            GatewaySource::Managed => {
                ReloadOutcome::done(format!("网关已重启以应用新配置（重载失败原因：{error}）"))
            }
            _ => match report.status.detail {
                Some(detail) => {
                    ReloadOutcome::skipped(format!("配置已保存，但网关重启失败：{detail}"))
                }
                None => ReloadOutcome::skipped(format!(
                    "配置已保存，但网关重启失败（重载失败原因：{error}）"
                )),
            },
        }
    }

    /// 显式停止自己拉起的实例。用户手动起的实例不受影响。
    pub async fn stop(&self) -> bool {
        let mut state = self.state.lock().await;
        match state.managed.take() {
            Some(managed) => {
                managed.shutdown().await;
                state.port = self.preferred_port;
                state.desktop_needs_config = false;
                true
            }
            None => false,
        }
    }

    /// 给驱动层用的入口快照：端口、是否就绪、本地令牌、模型列表。
    ///
    /// 端口取**当前**端口而不是 `preferred_port`：端口被别的进程占着时网关会退到
    /// 随机端口，拿首选端口拼 `BASE_URL` 会指向一个没人监听的地址，表现为
    /// 「模型没响应」，实际只是地址错了。
    pub async fn endpoint(&self) -> GatewayEndpoint {
        let state = self.state.lock().await;
        let token = self.token.as_deref();
        let status = router::probe(state.port, token).await;
        GatewayEndpoint {
            port: status.port,
            ready: status.is_usable(),
            detail: status.detail.clone(),
            token: self.token.clone(),
            models: status.models.clone(),
        }
    }

    fn source_of(&self, state: &State, status: &RouterStatus) -> GatewaySource {
        if state.managed.is_some() && status.is_usable() {
            return GatewaySource::Managed;
        }
        match status.mode {
            RouterMode::Ready | RouterMode::TooOld | RouterMode::TokenRequired => {
                GatewaySource::Attached
            }
            RouterMode::Absent | RouterMode::Foreign => GatewaySource::None,
        }
    }

    fn load_config(&self) -> Option<RouterConfig> {
        RouterConfig::load(&self.config_path).ok()
    }

    async fn spawn_at(&self, port: u16, config: &RouterConfig) -> Result<ManagedRouter, String> {
        let bin =
            router::resolve_binary().ok_or_else(|| "找不到 tomato-router 可执行文件".to_owned())?;
        let envs = provider_keys(config);
        // 绑父进程：Desk 退出（含崩溃）时 Router 自己收掉。
        //
        // v1.0.0 故意不传，为的是 Desk 关掉后 Codex Desktop 仍能用 8787；代价是升级时
        // 安装包覆盖不了正在跑的 `tomato-router.exe`——1.0.1 的自动更新就卡在
        // 「无法打开要写入的文件」。v1.0.2 起改回绑定：要共用网关的用户自己起一个
        // 外部实例，Desk 探测到就附着，不抢也不杀。
        router::spawn(
            &bin,
            &self.config_path,
            port,
            &envs,
            Some(std::process::id()),
        )
        .await
        .map_err(|error| match error {
            SpawnFailure::BinaryMissing(detail) => format!("找不到 tomato-router：{detail}"),
            other => other.message(),
        })
    }
}

/// 从 Credential Manager 取每个 provider 的上游密钥，返回 `(环境变量名, 值)`。
///
/// 读不到就跳过：那个 provider 会在 Router 侧报 `missing_api_key_env`，
/// 比在这里编一个空密钥让它 401 更好排查。
fn provider_keys(config: &RouterConfig) -> Vec<(String, String)> {
    let mut envs = Vec::new();
    for provider in &config.providers {
        let Some(name) = provider.api_key_env.as_deref() else {
            continue;
        };
        if name.trim().is_empty() {
            continue;
        }
        if let Ok(Some(key)) = secrets::get_router_provider_key(&provider.id) {
            envs.push((name.to_owned(), key));
        }
    }
    envs
}

/// 让系统分一个空闲端口再立刻释放。
fn free_port() -> Option<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").ok()?;
    let port = listener.local_addr().ok()?.port();
    drop(listener);
    Some(port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::agent::router::{ProviderSection, RouteSection, WireApi};

    fn config() -> RouterConfig {
        let mut provider = ProviderSection::new("relay");
        provider.base_url = "http://127.0.0.1:1/v1".into();
        provider.wire_api = WireApi::Chat;
        provider.api_key_env = Some("RELAY_KEY".into());
        RouterConfig {
            server: router::ServerSection::loopback(8787),
            providers: vec![provider],
            routes: vec![RouteSection {
                model: "*".into(),
                chain: vec!["relay".into()],
            }],
        }
    }

    /// 没有配置文件时不能拉起：空配置的 Router 起来只会 503。
    #[tokio::test]
    async fn missing_config_reports_none_instead_of_spawning() {
        let runtime = GatewayRuntime::new(
            18790,
            PathBuf::from("C:/definitely/not/here/router.toml"),
            None,
        );
        let report = runtime.ensure().await;
        assert_eq!(report.source, GatewaySource::None);
        assert!(!report.status.is_usable());
    }

    #[tokio::test]
    async fn stop_without_managed_instance_is_a_no_op() {
        let runtime = GatewayRuntime::new(18790, PathBuf::from("router.toml"), None);
        assert!(!runtime.stop().await);
    }

    #[test]
    fn provider_keys_skips_providers_without_env() {
        let mut config = config();
        config.providers[0].api_key_env = None;
        // 没有 api_key_env 的 provider 不产生环境变量。
        assert!(provider_keys(&config).is_empty());
    }

    #[test]
    fn free_port_is_usable() {
        let port = free_port().expect("分到端口");
        assert!(port > 1024);
    }
}
