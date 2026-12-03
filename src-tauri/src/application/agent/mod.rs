//! Agent 应用层：会话生命周期、事件合帧、网关托管。
//!
//! 依赖方向固定为 `commands → application → infrastructure/domain`；
//! 换 harness 只动 `infrastructure/agent/acp`，换网关只动 `infrastructure/agent/router`。

pub mod context;
pub mod failure;
pub mod gateway;
pub mod router_config;
pub mod session;
pub mod settings;
pub mod stream;

pub use gateway::{GatewayReport, GatewayRuntime, GatewaySource};
pub use router_config::{RouterConfigService, RouterConfigView, SaveOutcome};
pub use session::{AgentError, AgentRuntime, MESSAGE_WINDOW, SandboxPrune, TurnTimeouts};
pub use stream::{EventSink, StreamHub, TauriSink};
