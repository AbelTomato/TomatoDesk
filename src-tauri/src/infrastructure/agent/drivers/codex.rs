//! Codex 的启动投影（M5 填）。
//!
//! 与 TomatoAgent 的差别决定它不能复用同一份实现：
//!
//! - 走 `codex-acp` 适配器，通常是 `npx @zed-industries/codex-acp` 拉起来的，
//!   命令解析必须支持 `.cmd`（Windows 上只有 `npx.cmd`）。
//! - 网关地址与密钥写进它自己的 `config.toml`（`CODEX_HOME` 指向按会话隔离的目录），
//!   不能碰用户 `~/.codex`——Codex Desktop 正在用那份配置。
//! - MCP 注入方式由 spike S5 决定：透传 `mcpServers` 就走 `acp`，否则写配置文件。
//!
//! M4 只留骨架：明确报「尚未支持」，而不是悄悄回落到 pass-through——
//! 后者会起一个没有网关配置的 Codex，表现为「能连上但一问就 401」。

use crate::{domain::agent::Provider, infrastructure::agent::endpoint::GatewayEndpoint};

use super::{DriverError, LaunchContext};

pub fn plan(
    _provider: &Provider,
    _model: Option<&str>,
    _gateway: Option<&GatewayEndpoint>,
) -> Result<LaunchContext, DriverError> {
    Err(DriverError::Unsupported(
        "Codex 适配器在 M5 落地：需要先确认 codex-acp 是否透传 mcpServers、是否尊重 CODEX_HOME"
            .into(),
    ))
}
