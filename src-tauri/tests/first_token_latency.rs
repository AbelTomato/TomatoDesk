//! T9 首字延迟三段测量：`initialize` / `session/new` / 首个 `agent_message_chunk`。
//!
//! 这张表回答的是「用户按下发送，到看见第一个字」这段等待里时间花在哪。
//! 三段之外额外量了 `spawn`（进程起来的时间）：Codex 走 `npx`，这一段不便宜，
//! 和 `initialize` 混在一起会让「是进程慢还是握手慢」看不出来。
//!
//! **每次测量都是一个全新进程。** 用户开一条新会话时 Desk 就是新起一个进程，
//! 复用同一个进程会把 `initialize` 量成接近 0，得到一张漂亮但没用的表。
//!
//! 需要真实产物与可用上游，所以 `#[ignore]`：
//!
//! - `TOMATODESK_ROUTER_PORT`（默认 8787）上有就绪的 TomatoRouter，**且上游能出字**。
//!   只有网关就绪不够：上游不可达时永远等不到第一个 chunk，这一段会一直空着。
//! - `TOMATODESK_TOMATO_AGENT_BIN` 指向 onedir 里的 `tomato-agent.exe`（缺了就跳过这一列）
//! - `TOMATODESK_T9_MODEL` 指定模型键，默认取网关 `/v1/models` 的第一个
//!
//! ```powershell
//! $env:TOMATODESK_TOMATO_AGENT_BIN = "D:\...\dist\tomato-agent\tomato-agent.exe"
//! cargo test --test first_token_latency -- --ignored --nocapture
//! ```
//!
//! 与真实会话的两处差异，看数字时要记着：
//!
//! 1. `session/new` 不带 `mcpServers`。真实会话会注入数据面 MCP，多一次 stdio 握手；
//!    测试进程里 `current_exe()` 是测试二进制而不是 `tomatodesk.exe`，注入进去只会
//!    让 harness 起一个跑不动的 MCP server。
//! 2. 第一个 chunk 的耗时包含上游模型的首 token 时间。换模型、换上游，这一段就变，
//!    它不是 Desk 的固定开销。

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use tomatodesk_lib::{
    application::agent::GatewayRuntime,
    domain::agent::{
        HarnessKind, McpInjection, ProbeStatus, Provider, ProviderEndpoint, ProviderEnv,
        ProviderKind,
    },
    infrastructure::agent::{
        acp::{self, SessionUpdate},
        drivers,
        endpoint::GatewayEndpoint,
    },
};

/// 每个 harness 跑几次。取中位，所以至少 3 次；5 次是为了能看出抖动。
const RUNS: usize = 5;
/// 等第一个分片的预算。冷启动的上游第一次调用可能很慢，给足。
const FIRST_CHUNK_TIMEOUT: Duration = Duration::from_secs(90);
/// 送进去的那句话。要短、要必然出字，否则量的是「模型想多久」而不是「链路多久」。
const PROMPT: &str = "只回复两个字：收到";

#[derive(Debug, Clone, Copy)]
struct Sample {
    spawn_ms: f64,
    initialize_ms: f64,
    session_new_ms: f64,
    first_chunk_ms: f64,
}

/// 首个分片的正文预览。
///
/// 计时之外必须看一眼内容：有的 harness 会把用户那句话回显成一条
/// `agent_message_chunk`，只看毫秒数会得到「4ms 就出字」这种漂亮但假的结论。
fn preview(text: &str) -> String {
    let trimmed = text.trim();
    let head = trimmed.chars().take(40).collect::<String>();
    match trimmed.chars().count() > 40 {
        true => format!("{head}…"),
        false => head,
    }
}

/// 这条分片是不是「提示性文本」而不是模型正文。
///
/// Codex 的适配器不认识 Router 的模型名，会在回答之前先吐一条
/// `Model metadata for \`...\` not found, using fallback`。它确实是用户看到的
/// 第一个字，但它不是回答——把它算成首字延迟会让 Codex 看起来比谁都块，
/// 实际上那一轮还在等上游。判据只能是这串前缀：适配器没有给出别的标记。
fn is_advisory(text: &str) -> bool {
    text.trim_start().starts_with("Model metadata for")
}

impl Sample {
    /// 三段合计：从「进程已在跑」到「看见第一个字」。
    fn three_stages(&self) -> f64 {
        self.initialize_ms + self.session_new_ms + self.first_chunk_ms
    }

    /// 含进程启动：从「用户按下发送」到「看见第一个字」。
    fn end_to_end(&self) -> f64 {
        self.spawn_ms + self.three_stages()
    }
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// 按整棵树收尸。
///
/// 只调 `kill()` 不够：Windows 上它只杀直接子进程，Codex 是
/// `npx.cmd → cmd.exe → node.exe`，`cmd.exe` 死了 `node.exe` 还活着并握着管道，
/// 于是 spawn 里那两个读侧任务永远等不到 EOF，测试跑完不退出。
fn reap(process: &acp::AcpProcess) {
    process.kill();
    let Some(pid) = process.pid() else {
        return;
    };
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .output();
    }
    #[cfg(not(windows))]
    let _ = pid;
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

fn provider(
    id: &str,
    harness: HarnessKind,
    label: &str,
    command: String,
    args: Vec<String>,
    sandbox: &Path,
    endpoint: ProviderEndpoint,
) -> Provider {
    Provider {
        id: id.to_owned(),
        kind: ProviderKind::Acp,
        harness,
        label: label.to_owned(),
        command,
        args,
        cwd: sandbox.to_string_lossy().into_owned(),
        env: vec![ProviderEnv::new("TOMATODESK_LOG_LEVEL", "info")],
        endpoint,
        mcp_injection: McpInjection::Acp,
        readonly: true,
        enabled: true,
        probe_status: ProbeStatus::Unknown,
        last_error: None,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

/// 一列测量对象。`provider` 为 `None` 表示这台机器上凑不齐（缺产物 / 缺 npx）。
struct Column {
    name: &'static str,
    provider: Option<Provider>,
    skip: Option<String>,
}

fn columns(root: &Path) -> Vec<Column> {
    let tomato_agent = std::env::var("TOMATODESK_TOMATO_AGENT_BIN")
        .ok()
        .filter(|path| Path::new(path).is_file());
    let npx = acp::resolve_program("npx");
    let fake = PathBuf::from(env!("CARGO_BIN_EXE_fake-acp-agent"));

    vec![
        Column {
            name: "TomatoAgent",
            provider: tomato_agent.clone().map(|command| {
                provider(
                    "tomato-agent",
                    HarnessKind::TomatoAgent,
                    "TomatoAgent",
                    command,
                    vec!["acp".to_owned()],
                    &root.join("sandbox-tomato-agent"),
                    ProviderEndpoint::Chat,
                )
            }),
            skip: tomato_agent
                .is_none()
                .then(|| "未设置 TOMATODESK_TOMATO_AGENT_BIN".to_owned()),
        },
        Column {
            name: "Codex",
            provider: npx.clone().map(|command| {
                provider(
                    "codex",
                    HarnessKind::Codex,
                    "Codex",
                    command.to_string_lossy().into_owned(),
                    Vec::new(),
                    &root.join("sandbox-codex"),
                    ProviderEndpoint::Responses,
                )
            }),
            skip: npx.is_none().then(|| "PATH 上没有 npx".to_owned()),
        },
        Column {
            name: "假 Agent（基准）",
            provider: Some(provider(
                "fake",
                HarnessKind::Custom,
                "假 Agent",
                fake.to_string_lossy().into_owned(),
                Vec::new(),
                &root.join("sandbox-fake"),
                ProviderEndpoint::Chat,
            )),
            skip: None,
        },
    ]
}

/// 跑一次完整的三段。任何一步失败都直接返回原因，不吞成 0——
/// 一个 0 毫秒的 `initialize` 会让整张表看起来很正常，实际是测量没做成。
async fn measure_once(
    provider: &Provider,
    model: Option<&str>,
    endpoint: &GatewayEndpoint,
    root: &Path,
    run: usize,
) -> Result<(Sample, String), String> {
    let session_dir = root.join(provider.id.as_str()).join(format!("run-{run}"));
    std::fs::create_dir_all(&session_dir).map_err(|error| format!("建沙箱失败：{error}"))?;

    let context = drivers::plan(provider, model, Some(endpoint), Some(&session_dir))
        .map_err(|error| format!("组装启动上下文失败：{error}"))?;
    // 配置文件必须 spawn 之前落盘：Codex 只在启动时读一次 `config.toml`。
    for file in &context.files {
        if let Some(parent) = file.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("建配置目录失败：{error}"))?;
        }
        std::fs::write(&file.path, &file.contents)
            .map_err(|error| format!("写 {} 失败：{error}", file.path.display()))?;
    }

    let started = Instant::now();
    let spawned = acp::spawn(&context.command, &context.args, &context.cwd, &context.env)
        .await
        .map_err(|error| format!("起进程失败：{error}"))?;
    let spawn_ms = millis(started.elapsed());

    let client = spawned.process.client();
    let mut notifications = spawned.notifications;
    let stderr = || spawned.process.stderr_tail();

    let started = Instant::now();
    if let Err(error) = acp::initialize(&client, "1.0.0").await {
        reap(&spawned.process);
        return Err(format!("initialize 失败：{error}；stderr={:?}", stderr()));
    }
    let initialize_ms = millis(started.elapsed());

    let cwd = context.cwd.to_string_lossy().into_owned();
    let started = Instant::now();
    let session_id = match acp::new_session(&client, &cwd, Vec::new(), None).await {
        Ok(session_id) => session_id,
        Err(error) => {
            reap(&spawned.process);
            return Err(format!("session/new 失败：{error}；stderr={:?}", stderr()));
        }
    };
    let session_new_ms = millis(started.elapsed());

    let started = Instant::now();
    let turn_client = client.clone();
    let turn_session = session_id.clone();
    let turn =
        tokio::spawn(
            async move { acp::prompt(&turn_client, &turn_session, PROMPT.to_owned()).await },
        );

    // 先把 `session/new` 期间攒下的通知倒干净，否则会把握手期的杂项当成「第一个字」。
    while notifications.try_recv().is_ok() {}

    let mut first_chunk = None;
    let mut first_text = String::new();
    let mut advisories: Vec<String> = Vec::new();
    let deadline = tokio::time::Instant::now() + FIRST_CHUNK_TIMEOUT;
    while first_chunk.is_none() {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, notifications.recv()).await {
            Ok(Some(params)) => {
                let SessionUpdate::AgentMessageChunk { content } = params.update else {
                    continue;
                };
                let text = content.and_then(|block| block.text()).unwrap_or_default();
                if is_advisory(&text) {
                    advisories.push(preview(&text));
                    continue;
                }
                first_chunk = Some(millis(started.elapsed()));
                first_text = text;
            }
            // 进程退出或预算用完：两种情况都拿不到第一个字。
            Ok(None) | Err(_) => break,
        }
    }
    turn.abort();
    reap(&spawned.process);

    let first_chunk_ms = first_chunk.ok_or_else(|| {
        format!(
            "{}ms 内没有收到正文分片；stderr={:?}",
            FIRST_CHUNK_TIMEOUT.as_millis(),
            stderr()
        )
    })?;
    let first_text = match advisories.is_empty() {
        true => preview(&first_text),
        false => format!(
            "{}（先收到提示：{}）",
            preview(&first_text),
            advisories.join("；")
        ),
    };

    Ok((
        Sample {
            spawn_ms,
            initialize_ms,
            session_new_ms,
            first_chunk_ms,
        },
        first_text,
    ))
}

#[tokio::test]
#[ignore = "需要真实产物与可用上游，见文件头的手工运行命令"]
async fn first_token_latency_three_stages() {
    let port: u16 = std::env::var("TOMATODESK_ROUTER_PORT")
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(8787);

    let root = std::env::temp_dir().join(format!("tomatodesk-t9-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("temp dir");

    // 只读探测：网关由外部先起好，这里不负责拉起。
    let gateway = GatewayRuntime::new(port, root.join("router.toml"), None);
    let endpoint = gateway.endpoint().await;
    println!(
        "gateway: port={} ready={} models={:?} detail={:?}",
        endpoint.port, endpoint.ready, endpoint.models, endpoint.detail
    );
    assert!(
        endpoint.ready,
        "网关未就绪：{:?}。先起网关再测，否则 harness 连不上上游",
        endpoint.detail
    );

    let model = std::env::var("TOMATODESK_T9_MODEL")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .or_else(|| endpoint.models.first().cloned());
    println!("model: {model:?}\n");

    let mut results: Vec<(&str, Vec<Sample>)> = Vec::new();
    for column in columns(&root) {
        let Some(provider) = column.provider else {
            println!(
                "## {} — 跳过（{}）\n",
                column.name,
                column.skip.unwrap_or_else(|| "原因未知".to_owned())
            );
            continue;
        };
        println!("## {}", column.name);
        let mut samples = Vec::new();
        for run in 1..=RUNS {
            match measure_once(&provider, model.as_deref(), &endpoint, &root, run).await {
                Ok((sample, text)) => {
                    println!(
                        "run {run}: spawn={:.0}ms initialize={:.0}ms session/new={:.0}ms first_chunk={:.0}ms 合计={:.0}ms 首块={:?}",
                        sample.spawn_ms,
                        sample.initialize_ms,
                        sample.session_new_ms,
                        sample.first_chunk_ms,
                        sample.end_to_end(),
                        preview(&text)
                    );
                    samples.push(sample);
                }
                Err(error) => println!("run {run}: 失败 — {error}"),
            }
        }
        if samples.is_empty() {
            println!("（没有一次成功，这一列不进表）\n");
            continue;
        }
        println!();
        results.push((column.name, samples));
    }

    // 中位表：T9 要的九个数字在这里。
    println!("## 中位（{} 次）", RUNS);
    println!();
    println!("| harness | spawn | initialize | session/new | 首个 chunk | 三段合计 | 含启动 |");
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    for (name, samples) in &results {
        let median_of =
            |pick: fn(&Sample) -> f64| median(&samples.iter().map(pick).collect::<Vec<_>>());
        let three = median_of(Sample::three_stages);
        let total = median_of(Sample::end_to_end);
        println!(
            "| {name} | {:.0} | {:.0} | {:.0} | {:.0} | {:.0} | {:.0} |",
            median_of(|sample| sample.spawn_ms),
            median_of(|sample| sample.initialize_ms),
            median_of(|sample| sample.session_new_ms),
            median_of(|sample| sample.first_chunk_ms),
            three,
            total
        );
    }

    let _ = std::fs::remove_dir_all(&root);
}
