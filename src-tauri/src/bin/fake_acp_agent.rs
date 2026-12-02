//! 假 ACP agent：M1 的 harness 替身。
//!
//! 它存在的理由只有一个：让「发送 → 流式出字 → 取消 → 崩溃恢复」这条链路
//! 不依赖真实 harness 就能跑通。M2 把 `command` 换成 `opencode acp` 之后，
//! 这个文件连同 `fixtures` feature 一起不再参与发布构建。
//!
//! 行为约定（与 `docs/design/agent-acp-contract.md` 一致）：
//! - `initialize`：声明 `mcpCapabilities.http`，不声明 `fs.*` 与 `terminal`。
//! - `session/new`：返回固定 sessionId，把 `mcpServers` 原样写到 stderr（供断言注入正确）。
//! - `session/prompt`：按 30ms 一个字吐 `agent_message_chunk`，中途插一条
//!   `agent_thought_chunk` 与一次 `tool_call`，最后回 `stopReason: "end_turn"`。
//! - `session/cancel`：停吐，回 `stopReason: "cancelled"`。
//! - `FAKE_ACP_CRASH_AT=<n>`：吐到第 n 个 chunk 直接 exit(1)，用于测中途退出。
//! - `FAKE_ACP_DELAY_MS=<ms>`：吐字间隔，测试里调小以免等 6 秒。
//! - `FAKE_ACP_STDERR_BYTES=<n>`：启动后台写 n 字节 stderr，验证客户端排空正确。
//! - `FAKE_ACP_STALL_FIRST_MS=<ms>`：收下 prompt 后先干等这么久再吐第一个分片，
//!   用来测「首块超时」。
//! - `FAKE_ACP_STALL_GAP_MS=<ms>`：吐到第 30 个字符时插一段静默，用来测「块间超时」。
//!   两段静默都不回 `session/prompt`，也不理会 `session/cancel`——真实 harness 卡死时
//!   就是这个样子，客户端只能靠自己的预算收尾。

use std::{
    collections::HashMap,
    io::{BufRead, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use serde_json::{Value, json};

const SESSION_ID: &str = "fake-session-1";

/// 约 200 字，够验证流式渲染与合帧频率。
const REPLY: &str = "这是假 Agent 的一段流式输出，用来验证合帧之后的渲染是否顺畅。\
每一段文字都会以单独的分片推给客户端，客户端把它们按十六毫秒合并成一批再交给界面，\
因此界面上看到的应该是连续出字，而不是一跳一跳的整段出现。\
如果你看到的是整段突然出现，说明合帧窗口或者前端的批量灌入出了问题；\
如果字与字之间明显卡顿，则要去看事件频率是否真的降到了每秒六十批以内。\
这段文字还会在中间插入一条思考过程与一次工具调用，用来确认非增量事件不会被打散。";

fn main() {
    // 参数优先于环境变量：集成测试并行跑，进程级环境变量会互相干扰。
    let options = Options::from_args_and_env();
    let stdout = Arc::new(Mutex::new(()));
    let cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>> =
        Arc::new(Mutex::new(HashMap::new()));

    if let Some(bytes) = options.stderr_bytes {
        spawn_stderr_flood(bytes as usize);
    }

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(frame) = serde_json::from_str::<Value>(line) else {
            // 客户端不会发坏帧；真收到就记一行 stderr，别污染 stdout。
            eprintln!("fake-acp-agent: ignoring malformed frame");
            continue;
        };

        let method = frame["method"].as_str().unwrap_or_default().to_owned();
        let id = frame.get("id").cloned().unwrap_or(Value::Null);
        let params = frame.get("params").cloned().unwrap_or(Value::Null);

        match method.as_str() {
            "initialize" => {
                respond(
                    &stdout,
                    id,
                    json!({
                        "protocolVersion": 1,
                        "agentInfo": {"name": "fake-acp-agent", "title": "假 Agent", "version": env!("CARGO_PKG_VERSION")},
                        "agentCapabilities": {
                            "mcpCapabilities": {"http": true, "sse": false},
                            "loadSession": false,
                            "promptCapabilities": {"text": true},
                            "sessionCapabilities": if options.system_prompt {
                                json!({"systemPrompt": {"append": true}})
                            } else {
                                json!({})
                            }
                        },
                        "authMethods": []
                    }),
                );
            }
            "session/new" => {
                // 把 mcpServers 与 systemPrompt 原样打到 stderr：集成测试靠它断言注入内容。
                let system_prompt = params
                    .get("systemPrompt")
                    .and_then(|value| value.get("content"))
                    .and_then(Value::as_array)
                    .and_then(|blocks| blocks.first())
                    .and_then(|block| block["text"].as_str())
                    .unwrap_or("");
                eprintln!(
                    "fake-acp-agent: session/new mcpServers={} systemPrompt={system_prompt}",
                    params.get("mcpServers").cloned().unwrap_or(json!([]))
                );
                respond(&stdout, id, json!({"sessionId": SESSION_ID}));
            }
            "session/prompt" => {
                let session_id = params["sessionId"]
                    .as_str()
                    .unwrap_or(SESSION_ID)
                    .to_owned();
                let text = params["prompt"]
                    .as_array()
                    .and_then(|blocks| blocks.first())
                    .and_then(|block| block["text"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                let flag = Arc::new(AtomicBool::new(false));
                if let Ok(mut map) = cancels.lock() {
                    map.insert(session_id, flag.clone());
                }
                let stdout = stdout.clone();
                // 一轮对话在自己的线程里跑：主循环必须继续读 stdin，否则取消永远进不来。
                let crash_at = options.crash_at;
                let delay = options.delay_ms;
                let stall_first = options.stall_first_ms;
                let stall_gap = options.stall_gap_ms;
                thread::spawn(move || {
                    stream_reply(
                        &stdout,
                        id,
                        &text,
                        flag,
                        delay,
                        crash_at,
                        stall_first,
                        stall_gap,
                    );
                });
            }
            "session/cancel" => {
                let session_id = params["sessionId"].as_str().unwrap_or(SESSION_ID);
                let flag = cancels
                    .lock()
                    .ok()
                    .and_then(|map| map.get(session_id).cloned());
                if let Some(flag) = flag {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            _ => {
                if !id.is_null() {
                    respond_error(&stdout, id, -32601, "method not found");
                }
            }
        }
    }
}

/// 逐字吐正文，中途插思考与工具调用，最后回 `end_turn`。
#[allow(clippy::too_many_arguments)]
fn stream_reply(
    stdout: &Arc<Mutex<()>>,
    id: Value,
    prompt: &str,
    cancelled: Arc<AtomicBool>,
    delay: u64,
    crash_at: Option<u64>,
    stall_first: Option<u64>,
    stall_gap: Option<u64>,
) {
    // 用户说了什么要能被看见：回显到 stderr 便于排查（stdout 只放协议帧）。
    eprintln!("fake-acp-agent: prompt={prompt}");

    if let Some(ms) = stall_first {
        // 卡死不理会取消：真实的卡死也不会因为一句 cancel 就活过来。
        thread::sleep(Duration::from_millis(ms));
    }

    for (index, character) in REPLY.chars().enumerate() {
        if cancelled.load(Ordering::SeqCst) {
            respond(stdout, id, json!({"stopReason": "cancelled"}));
            return;
        }
        if crash_at == Some(index as u64) {
            eprintln!("fake-acp-agent: crashing at chunk {index} as requested");
            std::process::exit(1);
        }
        if index == 30
            && let Some(ms) = stall_gap
        {
            thread::sleep(Duration::from_millis(ms));
        }

        notify(
            stdout,
            json!({
                "sessionId": SESSION_ID,
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": character.to_string()}
                }
            }),
        );

        if index == 20 {
            notify(
                stdout,
                json!({
                    "sessionId": SESSION_ID,
                    "update": {
                        "sessionUpdate": "agent_thought_chunk",
                        "content": {"type": "text", "text": "先确认工作站里最近有什么，再决定怎么回答。"}
                    }
                }),
            );
        }
        if index == 40 {
            notify(
                stdout,
                json!({
                    "sessionId": SESSION_ID,
                    "update": {
                        "sessionUpdate": "tool_call",
                        "toolCallId": "call-1",
                        "title": "search_workstation",
                        "kind": "search",
                        "status": "in_progress"
                    }
                }),
            );
        }
        if index == 50 {
            notify(
                stdout,
                json!({
                    "sessionId": SESSION_ID,
                    "update": {
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "call-1",
                        "status": "completed"
                    }
                }),
            );
        }

        thread::sleep(Duration::from_millis(delay));
    }

    respond(stdout, id, json!({"stopReason": "end_turn"}));
}

fn notify(stdout: &Arc<Mutex<()>>, params: Value) {
    write_frame(
        stdout,
        json!({"jsonrpc": "2.0", "method": "session/update", "params": params}),
    );
}

fn respond(stdout: &Arc<Mutex<()>>, id: Value, result: Value) {
    write_frame(
        stdout,
        json!({"jsonrpc": "2.0", "id": id, "result": result}),
    );
}

fn respond_error(stdout: &Arc<Mutex<()>>, id: Value, code: i64, message: &str) {
    write_frame(
        stdout,
        json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
    );
}

fn write_frame(stdout: &Arc<Mutex<()>>, frame: Value) {
    // stdout 只允许协议帧，且必须一行一条：锁住整段写入，避免多线程交错。
    let _guard = stdout.lock().unwrap_or_else(|error| error.into_inner());
    let mut handle = std::io::stdout().lock();
    let _ = serde_json::to_writer(&mut handle, &frame);
    let _ = handle.write_all(b"\n");
    let _ = handle.flush();
}

fn spawn_stderr_flood(bytes: usize) {
    thread::spawn(move || {
        let chunk = "x".repeat(1024);
        let mut written = 0;
        let mut handle = std::io::stderr();
        while written < bytes {
            if handle.write_all(chunk.as_bytes()).is_err() {
                break;
            }
            written += chunk.len();
        }
        let _ = handle.write_all(b"\n");
        let _ = handle.flush();
    });
}

fn env_u64(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.trim().parse().ok()
}

/// 吐字节奏与故障注入。参数优先于环境变量。
struct Options {
    delay_ms: u64,
    crash_at: Option<u64>,
    stderr_bytes: Option<u64>,
    stall_first_ms: Option<u64>,
    stall_gap_ms: Option<u64>,
    /// 是否声明 `sessionCapabilities.systemPrompt`。默认声明；关掉用来测首条消息兜底。
    system_prompt: bool,
}

impl Options {
    fn from_args_and_env() -> Self {
        let mut options = Self {
            delay_ms: env_u64("FAKE_ACP_DELAY_MS").unwrap_or(30),
            crash_at: env_u64("FAKE_ACP_CRASH_AT"),
            stderr_bytes: env_u64("FAKE_ACP_STDERR_BYTES"),
            stall_first_ms: env_u64("FAKE_ACP_STALL_FIRST_MS"),
            stall_gap_ms: env_u64("FAKE_ACP_STALL_GAP_MS"),
            system_prompt: true,
        };

        let mut args = std::env::args().skip(1);
        while let Some(flag) = args.next() {
            // 布尔开关先处理：否则下一轮会把紧随其后的参数当值吞掉。
            if flag == "--no-system-prompt" {
                options.system_prompt = false;
                continue;
            }
            let value = args
                .next()
                .and_then(|value| value.trim().parse::<u64>().ok());
            match flag.as_str() {
                "--delay-ms" => options.delay_ms = value.unwrap_or(options.delay_ms),
                "--crash-at" => options.crash_at = value.or(options.crash_at),
                "--stderr-bytes" => options.stderr_bytes = value.or(options.stderr_bytes),
                "--stall-first-ms" => options.stall_first_ms = value.or(options.stall_first_ms),
                "--stall-gap-ms" => options.stall_gap_ms = value.or(options.stall_gap_ms),
                _ => {}
            }
        }
        options
    }
}
