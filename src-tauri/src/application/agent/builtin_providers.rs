//! 内置 harness 描述符：播种、刷新与默认挑选。
//!
//! 从 `session.rs` 外提：会话生命周期只管「建会话 → 收发 → 收尾」，
//! 描述符解析与默认挑选放这里，两边都更容易读。

use crate::{
    domain::agent::{
        HarnessKind, McpInjection, ProbeStatus, Provider, ProviderEndpoint, ProviderEnv,
        ProviderKind,
    },
    infrastructure::agent::{acp, drivers},
};

use super::session::{AgentError, AgentRuntime};

/// M1 的假 harness 标识。只在 `--features fixtures` 下写入，历史会话仍可能指向它。
pub const DEFAULT_PROVIDER_ID: &str = "fake";

/// 内置 harness 的固定 id。播种与「默认 harness」都按它认人。
pub const BUILTIN_PROVIDER_ID: &str = "tomato-agent";

/// Codex 的固定 id：v1.0.0 的第二个内置渠道。
pub const CODEX_PROVIDER_ID: &str = "codex";

impl AgentRuntime {
    /// 启动时补齐内置描述符，再（仅开发构建）写入假 agent。
    ///
    /// v1.0.1 起内置描述符不再是「用户配置」：每次启动都按当前解析结果刷新命令，
    /// 设置页只展示状态、不提供编辑。这样才能修掉「旧库里存着上一个 Node 版本 /
    /// 上一个 target 目录的绝对路径，界面永远显示命令缺失」这一类问题。
    pub fn bootstrap_providers(&self) -> Result<(), AgentError> {
        self.ensure_builtin_provider()?;
        #[cfg(any(test, feature = "fixtures"))]
        self.seed_default_provider()?;
        Ok(())
    }

    /// 写入/刷新内置描述符。返回值表示这次有没有改动。
    ///
    /// 找不到可执行文件时照样写，但 `enabled=false` + `Missing`——静默不写会让用户
    /// 以为「这个功能不存在」，而不是「只是没装」。
    ///
    /// v1.0.0 只有两条内置渠道：TomatoAgent（随包分发）与 Codex（走用户装的 npx）。
    /// OpenCode 推迟到 v1.1，这里不播种——旧库里已有的描述符仍然能读。
    pub fn ensure_builtin_provider(&self) -> Result<bool, AgentError> {
        let tomato = self.refresh_builtin(self.tomato_agent_provider())?;
        let codex = self.refresh_builtin(self.codex_provider())?;
        Ok(tomato || codex)
    }

    /// 命令、参数或启用状态变了才写库；没变就一个字都不动。
    ///
    /// 命令变了说明上次的探测结论说的是旧路径，必须清成 `Unknown`：否则界面会一直
    /// 挂着「未找到可执行文件：<旧路径>」，而文件其实早就在新位置。
    fn refresh_builtin(&self, provider: Provider) -> Result<bool, AgentError> {
        let existing = self.database.agent_providers().get(&provider.id)?;
        let changed = match &existing {
            None => true,
            Some(old) => {
                old.command != provider.command
                    || old.args != provider.args
                    || old.enabled != provider.enabled
            }
        };
        if !changed {
            return Ok(false);
        }
        self.database.agent_providers().upsert(&provider)?;
        if existing.is_some() {
            self.database
                .agent_providers()
                .set_probe(&provider.id, ProbeStatus::Unknown, None)?;
        }
        Ok(true)
    }

    fn tomato_agent_provider(&self) -> Provider {
        let found = drivers::resolve_harness_binary("tomato-agent");
        let command = found
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "tomato-agent".to_owned());
        Provider {
            id: BUILTIN_PROVIDER_ID.to_owned(),
            kind: ProviderKind::Acp,
            harness: HarnessKind::TomatoAgent,
            label: "TomatoAgent".to_owned(),
            command,
            args: vec!["acp".to_owned()],
            cwd: self
                .sandbox_for(BUILTIN_PROVIDER_ID)
                .to_string_lossy()
                .into_owned(),
            env: vec![ProviderEnv::new("TOMATODESK_LOG_LEVEL", "info")],
            endpoint: ProviderEndpoint::Chat,
            mcp_injection: McpInjection::Acp,
            readonly: true,
            enabled: found.is_some(),
            probe_status: match found {
                Some(_) => ProbeStatus::Unknown,
                None => ProbeStatus::Missing,
            },
            last_error: found.is_none().then(|| {
                "未找到 tomato-agent 可执行文件：未随包安装，或在设置里指定路径".to_owned()
            }),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    /// Codex 走用户自己装的 `npx`：Desk 不打包它，只负责把配置投影到会话目录。
    ///
    /// `args` 留空是故意的——空参数让 driver 用默认的 `-y @zed-industries/codex-acp`。
    /// 这里存的是**当前**解析结果，下次启动会重新解析：Node 升级换了版本目录时，
    /// 旧绝对路径会失效，靠 `refresh_builtin` 自动改过来。
    fn codex_provider(&self) -> Provider {
        // `npx` 在 Windows 上只有 `npx.cmd`，交给 `resolve_program` 补扩展名。
        // 找不到也照样写描述符：设置页要能看到「有 Codex，只是缺 npx」。
        let found = acp::resolve_program("npx");
        let command = found
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "npx".to_owned());
        Provider {
            id: CODEX_PROVIDER_ID.to_owned(),
            kind: ProviderKind::Acp,
            harness: HarnessKind::Codex,
            label: "Codex".to_owned(),
            command,
            args: Vec::new(),
            cwd: self
                .sandbox_for(CODEX_PROVIDER_ID)
                .to_string_lossy()
                .into_owned(),
            env: Vec::new(),
            // Codex 只认 Responses 入口；Router 内部会把 chat/messages 上游翻译过来。
            endpoint: ProviderEndpoint::Responses,
            mcp_injection: McpInjection::Acp,
            readonly: true,
            enabled: found.is_some(),
            probe_status: match found {
                Some(_) => ProbeStatus::Unknown,
                None => ProbeStatus::Missing,
            },
            last_error: found
                .is_none()
                .then(|| "未找到 npx：Codex 需要 Node.js（含 npm），装好后重启 Desk".to_owned()),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    /// 写入 M1 的假 harness 描述符。
    ///
    /// 只在 `test` / `fixtures` 下存在：发布构建不该有任何一条指向假 agent 的描述符。
    /// 每次启动都 upsert：调试构建的可执行文件位置会变，命令要跟着刷新；
    /// 探测结果不受影响（upsert 不碰 `probe_status`）。
    #[cfg(any(test, feature = "fixtures"))]
    pub fn seed_default_provider(&self) -> Result<(), AgentError> {
        let command = acp::resolve_fixture_agent()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "fake-acp-agent".to_owned());
        let provider = Provider {
            id: DEFAULT_PROVIDER_ID.to_owned(),
            kind: ProviderKind::Acp,
            harness: HarnessKind::Custom,
            label: "假 Agent（M1）".to_owned(),
            command,
            args: Vec::new(),
            cwd: self
                .sandbox_for(DEFAULT_PROVIDER_ID)
                .to_string_lossy()
                .into_owned(),
            env: Vec::new(),
            endpoint: ProviderEndpoint::Chat,
            mcp_injection: McpInjection::Acp,
            readonly: true,
            enabled: true,
            probe_status: ProbeStatus::Unknown,
            last_error: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        self.database.agent_providers().upsert(&provider)?;
        Ok(())
    }
}

/// 没指定 harness 时的挑选顺序：探测通过优先，其次按 harness 优先级，最后按 id 稳定排序。
///
/// 「探测通过优先」不是锦上添花：描述符里可能躺着装了一半的 harness，
/// 随手挑中它，新建的会话第一条消息就失败，而用户只是点了「新对话」。
///
/// 「harness 优先级」解决另一个坑：库里可能同时有 `fake`（fixtures 或历史升级）
/// 和 `tomato-agent`，两者都 `ok` 时按 id 排序会挑到 `fake`——界面上表现为
/// 「能聊天但一个工具都没有」。
pub(super) fn pick_default_provider(providers: &[Provider]) -> Option<&Provider> {
    providers
        .iter()
        .filter(|provider| provider.enabled)
        .min_by_key(|provider| {
            (
                // 先排除「这台机器上根本跑不起来」的：内置 Agent 不可用时，
                // 与其把会话建在一个必然失败的 harness 上，不如回落到能用的那条。
                u8::from(matches!(
                    provider.probe_status,
                    ProbeStatus::Missing | ProbeStatus::NotInstalled
                )),
                u8::from(provider.probe_status != ProbeStatus::Ok),
                provider.harness.priority(),
                provider.id.as_str(),
            )
        })
}
