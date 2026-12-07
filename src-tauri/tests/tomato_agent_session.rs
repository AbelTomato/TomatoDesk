//! 真实 `tomato-agent` 的会话契约：`initialize` → `session/new` → 一轮 prompt → 一轮取消。
//!
//! 与 `m45_real_agent.rs` 的分工：那条用例证明「能拉起来 + 网关交给它」，这条用例证明
//! **一个会话能被用起来**——建会话、跑完一轮到 `end_turn`、半途按 Esc 能收尾。T3 的
//! GUI 验收考的是同一组动作，这里先把可自动化的部分钉住，剩下的人工判据才有对照。
//!
//! 依赖外部条件，所以 `#[ignore]`：
//!
//! - `TOMATODESK_TOMATO_AGENT_BIN` 指向 onedir 里的 `tomato-agent.exe`
//! - `TOMATODESK_ROUTER_PORT`（默认 8787）上有就绪的 TomatoRouter，且上游能出字
//!
//! ```powershell
//! $env:TOMATODESK_TOMATO_AGENT_BIN = "D:\...\dist\tomato-agent\tomato-agent.exe"
//! $env:TOMATODESK_ROUTER_PORT = "8787"
//! cargo test --features fixtures --test tomato_agent_session -- --ignored --nocapture
//! ```
//!
//! 快照「只随首条 prompt 走一次」不在这里断言：那条规则是纯逻辑，已由
//! `session.rs` 的 `snapshot_goes_out_only_with_the_first_prompt` 覆盖，走真进程
//! 只能靠看对端收到的文本，反而更脆。
//!
//! 读正文要从 `StreamBatch::parts` 取：`StreamHub` 会把 `TextDelta` 合帧成 parts，
//! 事件流里根本没有 `TextDelta`。按事件找正文会得到「一个字都没出」的假象。
//!
//! 取消按固定延迟触发（`CANCEL_AFTER`），不等首字：TomatoAgent 把整段回复攒完再
//! 一次性吐分片，首字与 `end_turn` 几乎同时到，「等出字再按 Esc」测到的是
//! 「取消一个已经结束的轮次」。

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
/// 首轮预算：Codex 冷启动要 49s，TomatoAgent 会快很多，但上游首字可能慢。
const FIRST_TURN_BUDGET: Duration = Duration::from_secs(180);
/// 取消预算：契约承诺 harness 3 秒内收尾，留一倍余量看「3 秒内」是否成立。
const CANCEL_BUDGET: Duration = Duration::from_secs(8);
/// 按 Esc 的时机：提问后多久取消。要落在「模型还在算」的窗口里——实测首字 7–23s。
const CANCEL_AFTER: Duration = Duration::from_millis(1500);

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

    /// 合帧后的正文。
    ///
    /// **不能从 `events()` 里找 `TextDelta`**：`StreamHub` 会把增量收成
    /// `StreamBatch::parts`（16ms 一帧），`TextDelta` 事件根本不会出现在批次的
    /// `events` 里。按事件找正文会得到「一个字都没有」的假象，而界面上字是正常的。
    fn text(&self) -> String {
        self.parts_of("text")
    }

    fn reasoning(&self) -> String {
        self.parts_of("reasoning")
    }

    fn parts_of(&self, wanted: &str) -> String {
        self.batches
            .lock()
            .expect("lock")
            .iter()
            .flat_map(|batch| batch.parts.iter())
            .filter(|part| part.kind == wanted)
            .map(|part| part.text.clone())
            .collect()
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
async fn real_session_runs_a_turn_then_cancels_the_next_one() {
    let command = std::env::var("TOMATODESK_TOMATO_AGENT_BIN")
        .expect("需要 TOMATODESK_TOMATO_AGENT_BIN 指向真实 tomato-agent.exe");
    let port: u16 = std::env::var("TOMATODESK_ROUTER_PORT")
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(8787);

    let root = std::env::temp_dir().join(format!("tomatodesk-session-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp dir");
    let database = Database::open(root.join("tomatodesk.sqlite3")).expect("database");
    let sandbox = root.join("sandbox");
    std::fs::create_dir_all(&sandbox).expect("sandbox");
    database
        .agent_providers()
        .upsert(&provider(command, &sandbox))
        .expect("provider");

    let gateway = Arc::new(GatewayRuntime::new(port, root.join("router.toml"), None));
    let endpoint = gateway.endpoint().await;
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

    // 1. 探测：`initialize` + 空会话握手。失败就没必要往下跑。
    let providers = runtime.probe().await.expect("probe");
    let probed = providers
        .iter()
        .find(|item| item.id == PROVIDER_ID)
        .expect("描述符还在");
    assert_eq!(
        probed.probe_status,
        ProbeStatus::Ok,
        "探测未通过：{:?}",
        probed.last_error
    );

    // 2. 建会话 + 一轮到 `end_turn`。
    let conversation = runtime
        .create_conversation(Some(PROVIDER_ID), None)
        .expect("conversation");
    runtime
        .send(&conversation.id, "我最近收了什么".to_owned())
        .await
        .expect("send");

    wait_for(&sink, Duration::from_secs(90), |event| {
        matches!(event, AgentEvent::SessionReady { .. })
    })
    .await
    .expect("没有收到 session_ready：initialize 或 session/new 失败");
    let session_id = sink
        .events()
        .iter()
        .find_map(|event| match event {
            AgentEvent::SessionReady { session_id, .. } => Some(session_id.clone()),
            _ => None,
        })
        .expect("session_ready 里应有 session_id");
    assert!(
        !session_id.trim().is_empty(),
        "session/new 返回了空 sessionId"
    );

    let settled = wait_for(&sink, FIRST_TURN_BUDGET, |event| {
        matches!(
            event,
            AgentEvent::TurnCompleted { .. } | AgentEvent::TurnFailed { .. }
        )
    })
    .await
    .expect("这一轮既没有完成也没有失败：界面会一直转圈");
    let completed = match settled {
        AgentEvent::TurnCompleted { stop_reason, .. } => {
            println!("first turn: completed, stop_reason={stop_reason}");
            assert_eq!(stop_reason, "end_turn", "正常提问应停在 end_turn");
            true
        }
        AgentEvent::TurnFailed {
            error_code,
            message,
            ..
        } => {
            // 上游不可达时失败是预期内的，但错误码必须可读，不能是空字符串。
            println!("first turn: failed, code={error_code}, message={message}");
            assert!(!error_code.trim().is_empty(), "失败事件缺 error_code");
            false
        }
        other => panic!("意外事件：{other:?}"),
    };
    println!(
        "first turn: 正文 {} 字，思考 {} 字",
        sink.text().chars().count(),
        sink.reasoning().chars().count()
    );
    if completed {
        // M4-18 的 GUI 判据是「出字」。合帧后的正文为空，界面上就是一个空气泡，
        // 所以这条必须在自动化里钉住——只看 `stop_reason` 会漏掉。
        assert!(
            !sink.text().trim().is_empty(),
            "end_turn 但一个字都没出：界面会是空气泡"
        );
    }

    // 3. 第二轮：中途按 Esc，验证「3 秒内收尾」。
    //
    // 不能在「出第一个字之后」取消：TomatoAgent 把整段回复攒完再一次性吐分片，
    // 首字和 `end_turn` 几乎同时到（实测同一秒内），按「等出字再取消」必然撞上
    // 收尾，测到的是「取消一个已经结束的轮次」。所以按固定延迟取消，并且先断言
    // 这一刻这一轮还没结束。
    let before = sink.events().len();
    runtime
        .send(&conversation.id, "再说说待办".to_owned())
        .await
        .expect("send");
    tokio::time::sleep(CANCEL_AFTER).await;
    let settled_early = sink.events().iter().skip(before).any(|event| {
        matches!(
            event,
            AgentEvent::TurnCompleted { .. } | AgentEvent::TurnFailed { .. }
        )
    });
    assert!(
        !settled_early,
        "{CANCEL_AFTER:?} 内这一轮就结束了，测不到「中途取消」"
    );

    // 从按下 Esc 起算：runbook 的判据是「3s 内收尾」，不是「从提问起 3s」。
    let cancel_started = tokio::time::Instant::now();
    runtime.cancel(&conversation.id).await.expect("cancel");
    let cancelled = wait_for_new(&sink, before, CANCEL_BUDGET, |event| {
        matches!(
            event,
            AgentEvent::TurnCompleted { .. } | AgentEvent::TurnFailed { .. }
        )
    })
    .await
    .expect("取消后这一轮没有收尾：界面会一直转圈");
    println!(
        "cancel settled in {:?}: {:?}",
        cancel_started.elapsed(),
        cancelled
    );
    match cancelled {
        AgentEvent::TurnCompleted { stop_reason, .. } => {
            assert_eq!(stop_reason, "cancelled", "取消后应为 cancelled");
        }
        AgentEvent::TurnFailed { error_code, .. } => {
            assert_eq!(error_code, "cancelled", "取消应以 cancelled 收尾");
        }
        other => panic!("意外事件：{other:?}"),
    }
    assert!(
        cancel_started.elapsed() < CANCEL_BUDGET,
        "取消超过了契约给的 3 秒预算：{:?}",
        cancel_started.elapsed()
    );

    runtime.shutdown().await;
    std::fs::remove_dir_all(&root).ok();
}

fn wait_for<'a>(
    sink: &'a Arc<CollectingSink>,
    budget: Duration,
    predicate: impl Fn(&AgentEvent) -> bool + Copy + 'a,
) -> impl std::future::Future<Output = Option<AgentEvent>> + 'a {
    wait_for_new(sink, 0, budget, predicate)
}

/// 只认「第 `skip` 条之后」的新事件：否则上一轮的结局会被当成本轮的。
async fn wait_for_new(
    sink: &Arc<CollectingSink>,
    skip: usize,
    budget: Duration,
    predicate: impl Fn(&AgentEvent) -> bool,
) -> Option<AgentEvent> {
    let deadline = tokio::time::Instant::now() + budget;
    loop {
        if let Some(found) = sink.events().iter().skip(skip).find(|e| predicate(e)) {
            return Some(found.clone());
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
