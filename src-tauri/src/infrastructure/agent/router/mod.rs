//! Router 托管与附着：探测、`router.toml` 投影、拉起与校验。
//!
//! 分工：`probe` 只读不写（判断端口上是什么），`config` 负责把表单投影成 TOML
//! 并用 Router 自己的 `--check` 做闸，`spawn` 只在托管路径上用。
//!
//! **托管与附着不是同一件事的两个分支，是两种配置真源。** 托管时 `router.toml`
//! 归 Desk 写；附着时归用户（Router 控制台）。混着来会出现「Desk 里改了没生效」，
//! 所以调用方必须先定模式，再决定是否允许编辑。

mod chat;
mod config;
mod probe;
mod spawn;

pub use chat::{ChatMessage, chat_completion};
pub use config::{ProviderSection, RouteSection, RouterConfig, ServerSection, WireApi};
pub use probe::{
    DEFAULT_PORT, ProviderHealth, RouterMode, RouterStatus, admin_reload, probe, read_providers,
};
pub use spawn::{ManagedRouter, SpawnFailure, resolve_binary, spawn};
