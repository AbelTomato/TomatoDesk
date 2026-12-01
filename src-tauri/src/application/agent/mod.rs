//! Agent 应用层：会话生命周期与事件合帧。
//!
//! 依赖方向固定为 `commands → application → infrastructure/domain`；
//! 换 harness 只动 `infrastructure/agent/acp`。

pub mod session;
pub mod stream;

pub use session::{AgentError, AgentRuntime, MESSAGE_WINDOW};
pub use stream::{EventSink, StreamHub, TauriSink};
