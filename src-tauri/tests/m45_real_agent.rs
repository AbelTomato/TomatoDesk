//! M4.5 端到端：真实 `tomato-agent` 产物 + 真实网关。
//!
//! 这条用例回答的是「Desk 能不能把一个真 harness 拉起来，并把网关交给它」，
//! 不含「模型答得好不好」——后者要有能用的上游渠道。
//!
//! 它覆盖四个环节，任一环节错都会让真实用户看到「装了但起不来」：
//!
//! 1. `drivers::plan` 用真实网关端口组出 `TOMATODESK_LLM_*`（缺一个 TomatoAgent 退出码 2）。
//! 2. `acp::spawn` 在真实 onedir 目录里拉起进程（`_internal/` 齐全、cwd 是空沙箱）。
//! 3. `initialize` + `session/new` 走通，界面拿到 `session_ready`。
//! 4. 一轮 `session/prompt`：上游不可达时必须是明确的失败事件，而不是永远转圈。
//!
//! 依赖两样外部条件，所以 `#[ignore]`：
//!
//! - `TOMATODESK_TOMATO_AGENT_BIN` 指向 onedir 里的 `tomato-agent.exe`
//! - `TOMATODESK_ROUTER_PORT`（默认 8787）上有就绪的 TomatoRouter
//!
//! ```powershell
//! $env:TOMATODESK_TOMATO_AGENT_BIN = "D:\...\dist\tomato-agent\tomato-agent.exe"
//! cargo test --features fixtures --test m45_real_agent -- --ignored --nocapture
//! ```
//!
//! 不注入 MCP（`with_mcp_database`）：`session/new` 的 MCP 命令取
//! `std::env::current_exe()`，在测试进程里那是测试二进制而不是 `tomatodesk.exe`。
//! 数据面工具链路由 `tests/agent_stream.rs` 与手工验收覆盖。

// 用到的 `StreamHub::start_in_current_runtime` 只在 `fixtures` 下编译，整个文件
// 跟着 feature 门控：不带 feature 时编成空 crate，`cargo test` 与 clippy 仍然能过。
#![cfg(feature = "fixtures")]

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use tomatodesk_lib::{
    application::agent::{AgentRuntime, EventSink, GatewayRuntime, StreamHub},
    domain::agent::{
        AgentEvent, HarnessKind, McpInjection, ProbeStatus, Provider, ProviderEndpoint,
        ProviderEnv, ProviderKind, StreamBatch,
    },
    infrastructure::db::Database,
};

const PROVIDER_ID: &str = "tomato-agent";

#[derive(Default)]
struct CollectingSink {
    batches: Mutex<Vec<StreamBatch>>,
}

impl CollectingSink {
    fn events(&self) -> Vec<AgentEvent> {
        self.batches
            .lock()
            .expect("lock")
            .iter()
            .flat_map(|batch| batch.events.clone())
            .collect()
    }

    fn has_event(&self, predicate: impl Fn(&AgentEvent) -> bool) -> bool {
        self.events().iter().any(predicate)
    }
}

impl EventSink for CollectingSink {
    fn emit(&self, batch: &StreamBatch) {
        self.batches.lock().expect("lock").push(batch.clone());
    }
}

fn provider(command: String, sandbox: &std::path::Path) -> Provider {
    Provider {
        id: PROVIDER_ID.to_owned(),
        kind: ProviderKind::Acp,
        harness: HarnessKind::TomatoAgent,
        label: "TomatoAgent".to_owned(),
        command,
        args: vec!["acp".to_owned()],
        cwd: sandbox.to_string_lossy().into_owned(),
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

#[tokio::test]
#[ignore]
async fn real_agent_probes_then_answers_or_fails_loudly() {
    let command = std::env::var("TOMATODESK_TOMATO_AGENT_BIN")
        .expect("需要 TOMATODESK_TOMATO_AGENT_BIN 指向真实 tomato-agent.exe");
    let port: u16 = std::env::var("TOMATODESK_ROUTER_PORT")
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(8787);

    let root = std::env::temp_dir().join(format!("tomatodesk-m45-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp dir");
    let database_path = root.join("tomatodesk.sqlite3");
    let database = Database::open(&database_path).expect("database");

    let sandbox = root.join("sandbox");
    std::fs::create_dir_all(&sandbox).expect("sandbox");
    database
        .agent_providers()
        .upsert(&provider(command, &sandbox))
        .expect("provider");

    // 只读探测：不在这里拉起 Router，网关要由外部先起好。
    let gateway = Arc::new(GatewayRuntime::new(port, root.join("router.toml"), None));
    let endpoint = gateway.endpoint().await;
    println!(
        "gateway: port={} ready={} models={:?} detail={:?}",
        endpoint.port, endpoint.ready, endpoint.models, endpoint.detail
    );
    assert!(
        endpoint.ready,
        "网关未就绪：{:?}。先起番茄路由：tomato-router --config <router.toml>",
        endpoint.detail
    );

    let sink = Arc::new(CollectingSink::default());
    let hub = StreamHub::start_in_current_runtime(sink.clone());
    let runtime = Arc::new(
        AgentRuntime::new(database.clone(), hub, root.join("agent-sandbox")).with_gateway(gateway),
    );

    // 1. 探测：起进程 + 握手。这一步失败，界面上就是「装了但起不来」。
    let providers = runtime.probe().await.expect("probe");
    let probed = providers
        .iter()
        .find(|item| item.id == PROVIDER_ID)
        .expect("描述符还在");
    println!(
        "probe: status={:?} error={:?}",
        probed.probe_status, probed.last_error
    );
    assert_eq!(
        probed.probe_status,
        ProbeStatus::Ok,
        "探测未通过：{:?}",
        probed.last_error
    );

    // 2. 建会话 + 发一轮。`session_ready` 到达即证明 initialize / session/new /
    //    快照注入都走通了；prompt 的结局取决于上游是否可达。
    let conversation = runtime
        .create_conversation(Some(PROVIDER_ID), None)
        .expect("conversation");
    runtime
        .send(&conversation.id, "我最近收了什么".to_owned())
        .await
        .expect("send");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while tokio::time::Instant::now() < deadline {
        if sink.has_event(|event| matches!(event, AgentEvent::SessionReady { .. })) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let events = sink.events();
    let ready = events
        .iter()
        .find_map(|event| match event {
            AgentEvent::SessionReady { agent_name, .. } => Some(agent_name.clone()),
            _ => None,
        })
        .expect("没有收到 session_ready：initialize 或 session/new 失败");
    println!("session_ready: agent={ready:?}");

    // 3. 等这一轮的结局。上游不可达时应是 turn_failed，且错误码可读。
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    let mut outcome: Option<String> = None;
    while tokio::time::Instant::now() < deadline {
        if let Some(settled) = sink.events().iter().find_map(|event| match event {
            AgentEvent::TurnCompleted { stop_reason, .. } => {
                Some(format!("completed:{stop_reason}"))
            }
            AgentEvent::TurnFailed {
                error_code,
                message,
                ..
            } => Some(format!("failed:{error_code}:{message}")),
            _ => None,
        }) {
            outcome = Some(settled);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let outcome = outcome.expect("这一轮既没有完成也没有失败：界面会一直转圈");
    println!("turn outcome: {outcome}");
    // 上游是占位地址时这里会是 failed —— 那是预期结果，不是用例失败。
    // 真正要断言的是「有明确结局」，并且失败时错误码不是空的。
    if let Some(rest) = outcome.strip_prefix("failed:") {
        assert!(
            rest.split(':').next().is_some_and(|code| !code.is_empty()),
            "失败事件必须带错误码，否则前端没法给出可读文案"
        );
    }

    let _ = std::fs::remove_dir_all(&root);
}
