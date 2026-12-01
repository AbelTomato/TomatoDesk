// 假 agent 只在 `fixtures` feature 下编译，测试跟着它一起门控：
// 不带 feature 时这个文件编成空 crate，`cargo test` 仍然能过。
#![cfg(feature = "fixtures")]

//! M1 端到端：假 agent → ACP client → 归一化事件 → 16ms 合帧 → 落库。
//!
//! 三个必须覆盖的场景：正常流式、取消、中途崩溃。它们跑的都是真进程，
//! 只是把 `opencode acp` 换成了 `fake-acp-agent`——这正是 M1 的意义。

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use tomatodesk_lib::{
    application::agent::{AgentRuntime, EventSink, StreamHub},
    domain::agent::{
        AgentEvent, McpInjection, MessagePartKind, MessageStatus, ProbeStatus, Provider,
        ProviderEndpoint, ProviderKind, StreamBatch,
    },
    infrastructure::db::Database,
};

const FAKE_AGENT: &str = env!("CARGO_BIN_EXE_fake-acp-agent");
const PROVIDER_ID: &str = "fake";

#[derive(Default)]
struct CollectingSink {
    batches: Mutex<Vec<StreamBatch>>,
}

impl CollectingSink {
    fn batches(&self) -> Vec<StreamBatch> {
        self.batches.lock().expect("lock").clone()
    }

    fn events(&self) -> Vec<AgentEvent> {
        self.batches()
            .into_iter()
            .flat_map(|batch| batch.events)
            .collect()
    }

    fn text(&self) -> String {
        self.batches()
            .iter()
            .flat_map(|batch| batch.parts.iter())
            .filter(|part| part.kind == "text")
            .map(|part| part.text.clone())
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

struct Harness {
    runtime: Arc<AgentRuntime>,
    sink: Arc<CollectingSink>,
    database: Database,
    conversation_id: String,
}

impl Harness {
    fn new(args: &[&str]) -> Self {
        let database = Database::in_memory().expect("database");
        let provider = Provider {
            id: PROVIDER_ID.to_owned(),
            kind: ProviderKind::Acp,
            label: "假 Agent".to_owned(),
            command: FAKE_AGENT.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            // 每个测试一个沙箱目录，避免并行测试互相踩。
            cwd: std::env::temp_dir()
                .join(format!("tomatodesk-agent-test-{}", uuid::Uuid::new_v4()))
                .to_string_lossy()
                .into_owned(),
            endpoint: ProviderEndpoint::Chat,
            mcp_injection: McpInjection::Acp,
            readonly: true,
            enabled: true,
            probe_status: ProbeStatus::Unknown,
            last_error: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        database
            .agent_providers()
            .upsert(&provider)
            .expect("provider");

        let sink = Arc::new(CollectingSink::default());
        let hub = StreamHub::start_in_current_runtime(sink.clone());
        let sandbox_root =
            std::env::temp_dir().join(format!("tomatodesk-agent-sandbox-{}", uuid::Uuid::new_v4()));
        let runtime = Arc::new(AgentRuntime::new(database.clone(), hub, sandbox_root));
        let conversation = runtime
            .create_conversation(None)
            .expect("conversation should be created");

        Self {
            runtime,
            sink,
            database,
            conversation_id: conversation.id,
        }
    }

    async fn wait_for(&self, predicate: impl Fn(&Self) -> bool, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if predicate(self) {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn message(&self, id: &str) -> tomatodesk_lib::domain::agent::Message {
        self.database
            .agent_messages()
            .get(id)
            .expect("query")
            .expect("message should exist")
    }
}

#[tokio::test]
async fn streams_reply_and_completes() {
    let harness = Harness::new(&["--delay-ms", "1"]);
    let assistant = harness
        .runtime
        .send(&harness.conversation_id, "我最近收了什么".into())
        .await
        .expect("send should be accepted");

    let completed = harness
        .wait_for(
            |harness| {
                harness
                    .sink
                    .has_event(|event| matches!(event, AgentEvent::TurnCompleted { .. }))
            },
            Duration::from_secs(20),
        )
        .await;
    assert!(completed, "应在超时前收到 turn.completed");

    assert!(
        harness
            .sink
            .has_event(|event| matches!(event, AgentEvent::SessionReady { .. })),
        "握手成功要先发 session.ready"
    );

    let stored = harness.message(&assistant.id);
    assert_eq!(stored.status, MessageStatus::Complete);
    assert_eq!(stored.stop_reason.as_deref(), Some("end_turn"));
    assert!(!stored.content.is_empty(), "正文应已落库");
    assert!(
        stored
            .parts
            .iter()
            .any(|part| part.kind == MessagePartKind::ToolCall),
        "工具调用要作为分片留档"
    );

    // 合帧生效：正文批次远少于字数（假 agent 一次只吐一个字）。
    let text_batches = harness
        .sink
        .batches()
        .iter()
        .filter(|batch| !batch.parts.is_empty())
        .count();
    let characters = stored.content.chars().count();
    assert!(
        text_batches < characters / 2,
        "合帧应把 {characters} 个字压成少数几批，实际 {text_batches} 批"
    );

    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn cancel_keeps_partial_reply() {
    let harness = Harness::new(&["--delay-ms", "5"]);
    let assistant = harness
        .runtime
        .send(&harness.conversation_id, "讲一段长话".into())
        .await
        .expect("send should be accepted");

    let started = harness
        .wait_for(
            |harness| harness.sink.text().chars().count() >= 8,
            Duration::from_secs(20),
        )
        .await;
    assert!(started, "应先收到若干字再取消");

    harness
        .runtime
        .cancel(&harness.conversation_id)
        .await
        .expect("cancel should settle");

    let stored = harness.message(&assistant.id);
    assert_eq!(
        stored.status,
        MessageStatus::Interrupted,
        "取消后应是 interrupted"
    );
    assert_eq!(stored.stop_reason.as_deref(), Some("cancelled"));
    assert!(!stored.content.is_empty(), "已生成的内容要保留");

    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn crash_marks_message_failed() {
    let harness = Harness::new(&["--delay-ms", "1", "--crash-at", "5"]);
    let assistant = harness
        .runtime
        .send(&harness.conversation_id, "随便说点什么".into())
        .await
        .expect("send should be accepted");

    let failed = harness
        .wait_for(
            |harness| {
                harness
                    .sink
                    .has_event(|event| matches!(event, AgentEvent::TurnFailed { .. }))
            },
            Duration::from_secs(20),
        )
        .await;
    assert!(failed, "进程中途退出应发出 turn.failed");

    let stored = harness.message(&assistant.id);
    assert_eq!(stored.status, MessageStatus::Failed);
    assert_eq!(stored.error_code.as_deref(), Some("harness_exited"));

    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn stderr_flood_does_not_block_handshake() {
    // 1MB stderr：客户端不排空的话管道写满，握手会卡住直到超时。
    let harness = Harness::new(&["--delay-ms", "1", "--stderr-bytes", "1048576"]);
    let assistant = harness
        .runtime
        .send(&harness.conversation_id, "压一下 stderr".into())
        .await
        .expect("send should be accepted");

    let completed = harness
        .wait_for(
            |harness| {
                harness
                    .sink
                    .has_event(|event| matches!(event, AgentEvent::TurnCompleted { .. }))
            },
            Duration::from_secs(20),
        )
        .await;
    assert!(completed, "stderr 写满 1MB 不应影响握手与出字");

    let stored = harness.message(&assistant.id);
    assert_eq!(stored.status, MessageStatus::Complete);

    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn probe_reports_ok_for_working_harness() {
    let harness = Harness::new(&["--delay-ms", "1"]);
    let providers = harness.runtime.probe().await.expect("probe should run");
    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0].probe_status, ProbeStatus::Ok);
    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn probe_reports_missing_for_unknown_binary() {
    let harness = Harness::new(&["--delay-ms", "1"]);
    let mut provider = harness
        .database
        .agent_providers()
        .get(PROVIDER_ID)
        .expect("query")
        .expect("provider");
    provider.command = "tomatodesk-nonexistent-harness".to_owned();
    harness
        .database
        .agent_providers()
        .upsert(&provider)
        .expect("upsert");

    let providers = harness.runtime.probe().await.expect("probe should run");
    assert_eq!(providers[0].probe_status, ProbeStatus::Missing);
    assert!(providers[0].last_error.is_some(), "要留下可读原因");

    harness.runtime.shutdown().await;
}

#[tokio::test]
async fn restart_turns_leftover_streaming_into_interrupted() {
    // 模拟「流式过程中应用被杀」：库里留着 streaming，启动时统一收成 interrupted。
    let harness = Harness::new(&["--delay-ms", "1"]);
    let leftover = harness
        .database
        .agent_messages()
        .create(tomatodesk_lib::domain::agent::NewMessage {
            conversation_id: harness.conversation_id.clone(),
            role: tomatodesk_lib::domain::agent::MessageRole::Assistant,
            content: "半截回复".into(),
            status: MessageStatus::Streaming,
        })
        .expect("leftover message");

    let changed = harness.runtime.recover_interrupted().expect("recover");
    assert_eq!(changed, 1);

    let stored = harness.message(&leftover.id);
    assert_eq!(stored.status, MessageStatus::Interrupted);
    assert_eq!(stored.error_code.as_deref(), Some("interrupted_by_restart"));
    assert_eq!(stored.content, "半截回复", "已生成的内容不能丢");

    harness.runtime.shutdown().await;
}
