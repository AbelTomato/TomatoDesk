//! 真实 TomatoAgent 的启动验证：env 组装 → spawn → 握手。
//!
//! 与 `agent_stream` 的区别是「用的是真产物，不是 fake-acp-agent」。这条用例锁三件事，
//! 每一件单独都能让产物起不来：
//!
//! 1. `drivers::plan` 组出的四个 `TOMATODESK_LLM_*` 能被 TomatoAgent 接受（缺一个就退出码 2）。
//! 2. `acp::spawn` 在真实 onedir 目录里能拉起进程（`_internal/` 齐全、cwd 是空沙箱）。
//! 3. 握手完成后 `agentInfo.name` 是 `tomato-agent`——证明握到的不是别的 harness。
//!
//! 需要真实产物，所以 `#[ignore]`。手工跑：
//!
//! ```powershell
//! $env:TOMATODESK_TOMATO_AGENT_BIN = "D:\...\TomatoAgent\backend\dist\tomato-agent\tomato-agent.exe"
//! cargo test --features fixtures --test tomato_agent_handshake -- --ignored --nocapture
//! ```
//!
//! 不发 `session/prompt`：那要一条能用的上游渠道，属于端到端手工验收，不是这条用例的职责。

use tomatodesk_lib::{
    domain::agent::{
        HarnessKind, McpInjection, ProbeStatus, Provider, ProviderEndpoint, ProviderEnv,
        ProviderKind,
    },
    infrastructure::agent::{acp, drivers, endpoint::GatewayEndpoint},
};

fn provider() -> Provider {
    let command = std::env::var("TOMATODESK_TOMATO_AGENT_BIN")
        .expect("需要 TOMATODESK_TOMATO_AGENT_BIN 指向真实 tomato-agent.exe");
    Provider {
        id: "tomato-agent".into(),
        kind: ProviderKind::Acp,
        harness: HarnessKind::TomatoAgent,
        label: "TomatoAgent".into(),
        command,
        args: vec!["acp".into()],
        cwd: std::env::temp_dir()
            .join(format!("tomatodesk-handshake-{}", std::process::id()))
            .to_string_lossy()
            .into_owned(),
        env: vec![ProviderEnv::new("TOMATODESK_LOG_LEVEL", "info")],
        endpoint: ProviderEndpoint::Chat,
        mcp_injection: McpInjection::Acp,
        readonly: true,
        enabled: true,
        probe_status: ProbeStatus::Unknown,
        last_error: None,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

/// 网关端点是构造出来的，不真去连 Router：这条用例只验证「harness 能起来并握手」，
/// 不验证上游渠道是否可用。
fn endpoint() -> GatewayEndpoint {
    GatewayEndpoint {
        port: 18787,
        ready: true,
        detail: None,
        token: None,
        models: vec!["gpt-6-luna".into()],
    }
}

#[tokio::test]
#[ignore = "需要真实 tomato-agent 产物，见文件头的手工运行命令"]
async fn real_tomato_agent_handshakes_with_injected_env() {
    let provider = provider();
    let context =
        drivers::plan(&provider, None, Some(&endpoint()), None).expect("能组装启动上下文");

    // 契约 §8 的三个必填必须都在，缺一个产物就退出码 2。
    for name in [
        "TOMATODESK_LLM_BASE_URL",
        "TOMATODESK_LLM_API_KEY",
        "TOMATODESK_LLM_MODEL",
    ] {
        assert!(
            context.env.iter().any(|(key, _)| key == name),
            "{name} 没被注入"
        );
    }

    let spawned = acp::spawn(&context.command, &context.args, &context.cwd, &context.env)
        .await
        .expect("能拉起真实产物");
    let result = acp::initialize(&spawned.process.client(), "0.9.3").await;
    let stderr = spawned.process.stderr_tail();
    spawned.process.kill();

    let result = match result {
        Ok(result) => result,
        // 组装对了但握手失败时，stderr 是唯一能看出原因的地方。
        Err(error) => panic!("握手失败：{error}；stderr={stderr:?}"),
    };
    assert_eq!(result.protocol_version, Some(1));
    assert_eq!(result.agent_name().as_deref(), Some("TomatoAgent"));
    assert!(
        result.supports_system_prompt(),
        "TomatoAgent 应声明 sessionCapabilities.systemPrompt，快照因此能随 session/new 发"
    );
}
