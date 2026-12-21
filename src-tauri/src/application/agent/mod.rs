//! Agent 应用层：会话生命周期、事件合帧、网关托管。
//!
//! 依赖方向固定为 `commands → application → infrastructure/domain`；
//! 换 harness 只动 `infrastructure/agent/acp`，换网关只动 `infrastructure/agent/router`。

pub mod builtin_providers;
pub mod context;
pub mod failure;
pub mod gateway;
pub mod mcp_gateway;
mod mcp_injection;
pub mod router_config;
pub mod session;
mod stall;
pub mod stream;
pub mod title;

pub use gateway::{GatewayReport, GatewayRuntime, GatewaySource, ReloadOutcome};
pub use mcp_gateway::{GatewayEndpoint, McpGateway};
pub use router_config::{RouterConfigService, RouterConfigView, SaveOutcome};
pub use session::{AgentError, AgentPreferences, AgentRuntime, MESSAGE_WINDOW, SandboxPrune};
pub use stall::TurnTimeouts;
pub use stream::{EventSink, StreamHub, TauriSink};
pub use title::{TitleModel, TitleService};
