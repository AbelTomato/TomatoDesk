//! MCP 数据面：把工作站数据以只读工具暴露给 harness。
//!
//! 传输是 stdio（规范 §6.1 / D18）：harness 按需 spawn `tomatodesk --mcp-stdio`，
//! 子进程自己开一个只读 SQLite 连接，随会话退出。没有本地端口、没有令牌。
//!
//! 三层分工：`server` 管协议帧与循环，`protocol` 管 JSON-RPC 形状，
//! `tools` 管 SQL 与字段白名单。`limit` 单独一层，因为两条上限（8KB / 4KB）
//! 要在所有工具上统一生效，而不是每个工具自己记得截断。

pub mod gateway_client;
pub mod limit;
mod protocol;
mod server;
pub mod tools;

pub use server::{DB_PATH_ENV, run_stdio};
