//! 子进程生命周期：spawn、stdout 读循环、stderr 排空、退出回收。
//!
//! 这里有四个必须写对的点，每个都对应一种线上故障：
//!
//! 1. **stderr 必须排空。** 管道写满 64KB 后子进程会阻塞在写日志上，表现为「握手卡住」。
//!    stderr 读进环形缓冲（最近 200 行）供错误展示，不直接打印。
//! 2. **Windows 不弹黑框。** `CREATE_NO_WINDOW`；不走 shell，直接 spawn 可执行文件。
//! 3. **stdout 解析失败不要立刻杀。** 连续 5 行失败才判协议错误——一条混进来的日志
//!    不该把会话打死。
//! 4. **取消两段式。** 先发 `session/cancel` 等 `stopReason: cancelled`，超时才 kill；
//!    `kill_on_drop(true)` 兜底，会话对象被丢弃时不留孤儿。

use std::{
    collections::VecDeque,
    path::Path,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::{Notify, mpsc},
};

use super::{
    client::AcpClient,
    error::{AcpError, AcpResult},
    frame,
    protocol::{IncomingFrame, METHOD_SESSION_UPDATE, SessionUpdateParams},
};

/// stderr 环形缓冲保留的行数：够看清最后一次报错，又不会无限涨。
const STDERR_TAIL_LINES: usize = 200;
/// 连续多少行解析失败才判定协议错误。
const MAX_PARSE_FAILURES: u32 = 5;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct AcpProcess {
    client: Arc<AcpClient>,
    kill: Arc<Notify>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    exited: Arc<AtomicBool>,
}

/// spawn 的产物：进程句柄 + 通知接收端。
///
/// 通知只能有一个消费者（会话的事件泵），所以接收端从 spawn 直接交出去，
/// 不放在 `AcpProcess` 里被多个调用方抢。
pub struct SpawnedAgent {
    pub process: AcpProcess,
    pub notifications: mpsc::UnboundedReceiver<SessionUpdateParams>,
}

impl AcpProcess {
    pub fn client(&self) -> Arc<AcpClient> {
        self.client.clone()
    }

    /// 进程是否还活着。取消超时、命令层判断「会话还能不能用」都看这个。
    pub fn is_running(&self) -> bool {
        !self.exited.load(Ordering::SeqCst)
    }

    /// 最近若干行 stderr，用于错误展示。
    pub fn stderr_tail(&self) -> Vec<String> {
        self.stderr_tail
            .lock()
            .map(|lines| lines.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// 强杀。只在「取消两段式」的超时分支与回收会话时使用。
    pub fn kill(&self) {
        self.kill.notify_one();
    }
}

/// 启动 harness 进程并接好三条管道。
///
/// `cwd` 必须是空沙箱目录：harness 在 cwd 里找不到任何工作站数据。
pub async fn spawn(command: &str, args: &[String], cwd: &Path) -> AcpResult<SpawnedAgent> {
    if command.trim().is_empty() {
        return Err(AcpError::Spawn("harness 命令为空".into()));
    }
    if !cwd.exists() {
        // 沙箱目录不存在时 harness 会直接失败，错误还很难看懂；这里提前建好。
        std::fs::create_dir_all(cwd)
            .map_err(|error| AcpError::Spawn(format!("创建沙箱目录失败：{error}")))?;
    }

    let mut cmd = tokio::process::Command::new(command);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|error| AcpError::Spawn(format!("{command}：{error}")))?;

    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| AcpError::Spawn("无法获取 stdin".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AcpError::Spawn("无法获取 stdout".into()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| AcpError::Spawn("无法获取 stderr".into()))?;

    let (outgoing, mut outgoing_rx) = mpsc::unbounded_channel::<String>();
    let (notifications_tx, notifications) = mpsc::unbounded_channel::<SessionUpdateParams>();
    let client = Arc::new(AcpClient::new(outgoing));
    let kill = Arc::new(Notify::new());
    let exited = Arc::new(AtomicBool::new(false));
    let stderr_tail = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_TAIL_LINES)));

    // 写侧：一行一帧，写完 flush。stdin 在通道关闭时随任务结束一起关掉，
    // 契约要求 harness 见到 stdin 关闭后自行退出。
    tokio::spawn(async move {
        let mut stdin = stdin;
        while let Some(line) = outgoing_rx.recv().await {
            if stdin.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            if stdin.flush().await.is_err() {
                break;
            }
        }
        let _ = stdin.shutdown().await;
    });

    // stderr：只排空、不打印，留最近 200 行。
    tokio::spawn(drain_stderr(stderr, stderr_tail.clone()));

    // stdout：协议帧。
    tokio::spawn(read_stdout(stdout, client.clone(), notifications_tx));

    // 退出回收：正常退出与强杀都从这里走，保证 pending 请求不会永远挂着。
    {
        let client = client.clone();
        let exited = exited.clone();
        let kill = kill.clone();
        tokio::spawn(async move {
            let status = tokio::select! {
                status = child.wait() => status,
                _ = kill.notified() => {
                    let _ = child.start_kill();
                    child.wait().await
                }
            };
            let code = status.ok().and_then(|status| status.code());
            exited.store(true, Ordering::SeqCst);
            client.fail_all(AcpError::Exited(code));
        });
    }

    Ok(SpawnedAgent {
        process: AcpProcess {
            client,
            kill,
            stderr_tail,
            exited,
        },
        notifications,
    })
}

async fn drain_stderr(stderr: tokio::process::ChildStderr, tail: Arc<Mutex<VecDeque<String>>>) {
    let mut reader = BufReader::new(stderr);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if let Ok(mut tail) = tail.lock() {
                    if tail.len() == STDERR_TAIL_LINES {
                        tail.pop_front();
                    }
                    tail.push_back(line.trim_end().to_owned());
                }
            }
        }
    }
}

async fn read_stdout(
    stdout: tokio::process::ChildStdout,
    client: Arc<AcpClient>,
    notifications: mpsc::UnboundedSender<SessionUpdateParams>,
) {
    let mut reader = BufReader::new(stdout);
    let mut buffer = String::new();
    let mut failures = 0u32;

    loop {
        buffer.clear();
        match reader.read_line(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if buffer.trim().is_empty() {
            continue;
        }

        let frame = match frame::decode(&buffer) {
            Ok(frame) => {
                failures = 0;
                frame
            }
            Err(_) => {
                failures += 1;
                if failures >= MAX_PARSE_FAILURES {
                    client.fail_all(AcpError::Protocol(format!(
                        "连续 {MAX_PARSE_FAILURES} 行无法解析为协议帧"
                    )));
                    break;
                }
                continue;
            }
        };

        handle_frame(frame, &client, &notifications);
    }

    // stdout 结束说明进程正在退出；等待任务会补上带退出码的失败通知，
    // 这里先让等待方别继续挂着。
    client.fail_all(AcpError::Exited(None));
}

fn handle_frame(
    frame: IncomingFrame,
    client: &AcpClient,
    notifications: &mpsc::UnboundedSender<SessionUpdateParams>,
) {
    if frame.is_response() {
        let Some(id) = frame.numeric_id() else {
            return;
        };
        if let Some(error) = frame.error {
            client.resolve(id, Err(AcpError::Protocol(error.describe())));
        } else {
            client.resolve(id, Ok(frame.result.unwrap_or(Value::Null)));
        }
        return;
    }

    if let Some(method) = frame.method.as_deref() {
        if method == METHOD_SESSION_UPDATE {
            if let Some(params) = frame
                .params
                .and_then(|params| serde_json::from_value::<SessionUpdateParams>(params).ok())
            {
                // 接收端随会话一起销毁，发送失败说明没人关心了，忽略即可。
                let _ = notifications.send(params);
            }
            return;
        }

        // harness 主动发来的请求：本版一律不配合。
        if let Some(id) = frame.id.clone() {
            let _ = client.send_raw(reply_to_agent_request(id, method));
        }
    }
}

/// 对 harness 的请求给出「拒绝」回复。
///
/// `session/request_permission` 按 ACP 语义回 `cancelled`（等价于拒绝）；
/// 其余方法回 JSON-RPC `-32601`，让 harness 知道这条路走不通，而不是傻等。
fn reply_to_agent_request(id: Value, method: &str) -> String {
    let response = if method == "session/request_permission" {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {"outcome": {"outcome": "cancelled"}}
        })
    } else {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": -32601, "message": format!("unsupported method: {method}")}
        })
    };
    let mut line = serde_json::to_string(&response).unwrap_or_default();
    line.push('\n');
    line
}
