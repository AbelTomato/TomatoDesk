//! Application services coordinate use cases across domain and infrastructure.

/// Agent 会话生命周期对集成测试可见；其余用例仍只在 crate 内使用。
pub mod agent;
pub mod approval;
pub(crate) mod captures;
pub(crate) mod digest;
pub(crate) mod export;
pub(crate) mod github;
pub(crate) mod inbox;
pub(crate) mod tasks;
pub(crate) mod updater;
