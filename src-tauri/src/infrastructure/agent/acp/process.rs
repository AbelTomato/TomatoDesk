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
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, LazyLock, Mutex,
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
    protocol::{
        IncomingFrame, METHOD_SESSION_REQUEST_PERMISSION, METHOD_SESSION_UPDATE,
        SessionUpdateParams,
    },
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
    /// 直接子进程的 pid。进程还没起来或已经回收时为 `None`。
    ///
    /// 留着它是为了「按整棵树收尸」：Windows 上 `start_kill` 只杀直接子进程，
    /// Codex 走的是 `npx.cmd → cmd.exe → node.exe`，杀掉 `cmd.exe` 之后
    /// `node.exe` 还在，它握着管道，读侧线程就一直退不出去。
    pid: Option<u32>,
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

    /// 直接子进程的 pid。测量脚本与诊断用它来按整棵树收尸，产品逻辑不依赖它。
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }
}

/// 把描述符里的 `command` 解析成真实可执行文件。
///
/// 为什么不能直接把字符串交给 `Command::new`：Windows 的 `CreateProcess` **不走
/// PATHEXT**，`npx` 在 PATH 上只有 `npx.cmd`，直接 spawn 会报 `program not found`。
/// M5 的 Codex 走 `npx`，这条不是可选优化。
///
/// 顺序：带分隔符的当路径（补 `.exe`/`.cmd`/`.bat`）→ PATH 上依次试
/// `name`、`name.exe`、`name.cmd`、`name.bat`。返回第一个存在的。
pub fn resolve_program(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    let looks_like_path = command.contains('/') || command.contains('\\');
    let path = Path::new(command);
    if looks_like_path || path.is_absolute() {
        return with_extension(path);
    }
    let paths = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&paths) {
        if let Some(found) = with_extension(&directory.join(command)) {
            return Some(found);
        }
    }
    None
}

/// 原样命中优先，其次按 Windows 的可执行扩展名补全。
///
/// 例外是无扩展名的文件：Node 的 bin 目录里 `npx` 是给 sh 用的脚本，和 `npx.cmd`
/// 并存。原样返回 `npx` 会让 `CreateProcess` 报 `os error 193`（不是有效的 Win32
/// 应用程序），所以必须先补 `PATHEXT` 再退回原路径。
fn with_extension(path: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if path.extension().is_none() {
            for extension in ["exe", "cmd", "bat"] {
                let candidate = path.with_extension(extension);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    #[cfg(windows)]
    {
        for extension in ["exe", "cmd", "bat"] {
            let candidate = path.with_extension(extension);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// 批处理文件必须经 `cmd.exe /C` 拉起：`CreateProcess` 不能直接执行 `.cmd`。
fn launcher(program: &Path) -> tokio::process::Command {
    #[cfg(windows)]
    {
        let batch = program
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat")
            });
        if batch {
            let mut command = tokio::process::Command::new("cmd.exe");
            command.arg("/C").arg(program);
            return command;
        }
    }
    tokio::process::Command::new(program)
}

/// 启动 harness 进程并接好三条管道。
///
/// `cwd` 必须是空沙箱目录：harness 在 cwd 里找不到任何工作站数据。
/// `env` 是 Desk 注入的变量（`TOMATODESK_LLM_*` 之类），**只增不清**：
/// `tomato-agent` 需要继承 `PATH` / `SYSTEMROOT`，`npx` 更是离开 `PATH` 就找不到 node。
pub async fn spawn(
    command: &str,
    args: &[String],
    cwd: &Path,
    env: &[(String, String)],
) -> AcpResult<SpawnedAgent> {
    if command.trim().is_empty() {
        return Err(AcpError::Spawn("harness 命令为空".into()));
    }
    if !cwd.exists() {
        // 沙箱目录不存在时 harness 会直接失败，错误还很难看懂；这里提前建好。
        std::fs::create_dir_all(cwd)
            .map_err(|error| AcpError::Spawn(format!("创建沙箱目录失败：{error}")))?;
    }

    let program = resolve_program(command)
        .ok_or_else(|| AcpError::Spawn(format!("未找到可执行文件：{command}")))?;
    let mut cmd = launcher(&program);
    cmd.args(args)
        .envs(env.iter().map(|(name, value)| (name, value)))
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|error| AcpError::Spawn(format!("{}：{error}", program.display())))?;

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
    // 必须在把 `child` 交给回收任务之前取：之后就只剩回收任务能看见它了。
    let pid = child.id();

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
            pid,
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
        let params = frame.params.clone().unwrap_or(Value::Null);
        if method == METHOD_SESSION_UPDATE {
            if let Ok(params) = serde_json::from_value::<SessionUpdateParams>(params) {
                // 接收端随会话一起销毁，发送失败说明没人关心了，忽略即可。
                let _ = notifications.send(params);
            }
            return;
        }

        // harness 主动发来的请求：只放行只读工具，其余一律不配合。
        if let Some(id) = frame.id.clone() {
            let _ = client.send_raw(reply_to_agent_request(id, method, &params));
        }
    }
}

/// 对 harness 的请求给出回复。
///
/// 默认是拒绝：Desk 让 Agent 在空沙箱里只读运行，任何「请求批准」都不该被悄悄放行。
/// 唯一的例外是 MCP 只读工具——实测发现有的 harness 把「执行 MCP 工具」也算作需要
/// 批准的调用，一律回 `cancelled` 会让 Agent 停在「我要去查」然后什么也查不到，
/// 而用户完全不知道发生了什么。
///
/// 边界写在这里，免得以后被当成「偷偷放宽了权限」：
/// - 只批 `workstation_overview` / `search_workstation`（本仓库 MCP server 的全部工具），
///   以及 ACP 标为 `kind: "read"` 的调用。沙箱是空目录，读不到用户文件。
/// - 工具名从标题或正文里认（两种 harness 形状不同，见 `named_tool`），
///   但只认冻结清单里的名字：名字对不上就是拒绝。
/// - 写类（`edit` / `delete` / `move` / `execute`）永远拒绝，不因为名字像就放行。
/// - 只给 `allow_once`：允许一次比允许一辈子安全，下次调用 harness 还会再问。
/// - 其余方法回 JSON-RPC `-32601`，让 harness 知道这条路走不通，而不是傻等。
fn reply_to_agent_request(id: Value, method: &str, params: &Value) -> String {
    let response = if method == METHOD_SESSION_REQUEST_PERMISSION {
        match readonly_approval(params) {
            Some(option_id) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"outcome": {"outcome": "selected", "optionId": option_id}}
            }),
            None => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"outcome": {"outcome": "cancelled"}}
            }),
        }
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

/// 本仓库 MCP server 暴露的全部工具，直接从冻结清单派生。
/// 全是只读查询，所以可以整体放行；加工具时不需要再改这里。
static READ_ONLY_TOOLS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    crate::infrastructure::agent::mcp::tools::specs(&crate::domain::agent::DataScopes::default())
        .into_iter()
        .map(|spec| spec.name)
        .collect()
});

/// 该批就返回要选的 `optionId`，不该批返回 `None`。
fn readonly_approval(params: &Value) -> Option<String> {
    let tool_call = params.get("toolCall")?;
    if !is_read_only(tool_call) {
        return None;
    }
    let options = params.get("options")?.as_array()?;
    let allow = |kind: &str| kind.starts_with("allow");
    options
        .iter()
        .find(|option| option_kind(option) == Some("allow_once"))
        .or_else(|| {
            options
                .iter()
                .find(|option| option_kind(option).is_some_and(allow))
        })
        .and_then(|option| option.get("optionId").and_then(Value::as_str))
        .map(str::to_owned)
}

fn option_kind(option: &Value) -> Option<&str> {
    option.get("kind").and_then(Value::as_str)
}

/// 只读判据。`kind` 是 ACP 的分类（`read` / `edit` / `execute` / `fetch` …），
/// 但 MCP 工具调用常被标成 `other`，所以还要从标题或正文里认出工具名。
fn is_read_only(tool_call: &Value) -> bool {
    if tool_call.get("kind").and_then(Value::as_str) == Some("read") {
        return true;
    }
    named_tool(tool_call).is_some_and(|tool| READ_ONLY_TOOLS.contains(tool))
}

/// 从审批请求里取出「要跑的是哪个工具」。
///
/// 两种形状都得认：
/// - TomatoAgent：`title` 直接就是工具名（`search_workstation`）。
/// - Codex：`title` 固定是 `Approve MCP tool call`，工具名只出现在正文
///   `Allow the tomatodesk MCP server to run tool "get_recent_activity"?` 里。
///   只认标题的话，Codex 的每一次 MCP 调用都会被回 `cancelled`——表现为
///   「Agent 说我要去查，然后 90 秒什么都不出来」。
fn named_tool(tool_call: &Value) -> Option<&str> {
    let title = tool_call
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if let Some(tool) = READ_ONLY_TOOLS
        .iter()
        .copied()
        .find(|tool| mentions(title, tool))
    {
        return Some(tool);
    }
    let message = tool_call.pointer("/rawInput/request/message")?.as_str()?;
    let (_, rest) = message.split_once("run tool \"")?;
    let (name, _) = rest.split_once('"')?;
    Some(name)
}

/// 工具名必须作为独立词出现：`search_workstation_v2` 不能因为前缀相同就放行。
fn mentions(haystack: &str, tool: &str) -> bool {
    let mut from = 0;
    while let Some(offset) = haystack[from..].find(tool) {
        let begin = from + offset;
        let end = begin + tool.len();
        let clean_before = haystack[..begin]
            .chars()
            .next_back()
            .is_none_or(|c| !is_word(c));
        let clean_after = haystack[end..].chars().next().is_none_or(|c| !is_word(c));
        if clean_before && clean_after {
            return true;
        }
        from = end;
    }
    false
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn permission(tool_call: Value, options: Value) -> Value {
        json!({"sessionId": "s1", "toolCall": tool_call, "options": options})
    }
    fn allow_options() -> Value {
        json!([
            {"optionId": "no", "name": "拒绝", "kind": "reject_once"},
            {"optionId": "yes", "name": "允许一次", "kind": "allow_once"},
            {"optionId": "always", "name": "总是允许", "kind": "allow_always"}
        ])
    }

    fn outcome(line: &str) -> Value {
        let frame: Value = serde_json::from_str(line.trim()).expect("合法 JSON");
        frame["result"]["outcome"].clone()
    }

    /// 权限白名单必须与冻结清单同步：手写列表漏一个，Agent 就会停在「要去查」。
    #[test]
    fn read_only_tools_are_derived_from_the_frozen_list() {
        assert_eq!(READ_ONLY_TOOLS.len(), 10);
        assert!(READ_ONLY_TOOLS.contains("workstation_overview"));
        assert!(READ_ONLY_TOOLS.contains("get_recent_activity"));
        assert!(!READ_ONLY_TOOLS.contains("delete_everything"));
    }

    /// 只读 MCP 工具必须放行，否则 Agent 停在「我要去查」什么也查不到。
    #[test]
    fn approves_read_only_mcp_tools() {
        let params = permission(
            json!({"toolCallId": "c1", "title": "search_workstation", "kind": "other"}),
            allow_options(),
        );
        let reply = reply_to_agent_request(json!(7), METHOD_SESSION_REQUEST_PERMISSION, &params);
        let outcome = outcome(&reply);
        assert_eq!(outcome["outcome"], "selected");
        // 只给一次性授权：允许一辈子比允许一次危险得多。
        assert_eq!(outcome["optionId"], "yes");
    }

    /// Codex 的 MCP 审批：标题固定是 `Approve MCP tool call`，工具名只在正文里。
    ///
    /// 只认标题的话这里会回 `cancelled`——Codex 的每一次数据面调用都失败，
    /// 界面上表现为「Agent 说要去查，然后一直转到超时」。
    #[test]
    fn approves_codex_mcp_tool_calls() {
        let params = permission(
            json!({
                "toolCallId": "c5",
                "status": "pending",
                "title": "Approve MCP tool call",
                "kind": "other",
                "rawInput": {
                    "server_name": "tomatodesk",
                    "request": {
                        "mode": "form",
                        "message": "Allow the tomatodesk MCP server to run tool \"get_recent_activity\"?"
                    }
                }
            }),
            allow_options(),
        );
        let reply = reply_to_agent_request(json!(13), METHOD_SESSION_REQUEST_PERMISSION, &params);
        let outcome = outcome(&reply);
        assert_eq!(outcome["outcome"], "selected");
        assert_eq!(outcome["optionId"], "yes");
    }

    /// 正文里点名的工具不在冻结清单里，照样拒绝。
    #[test]
    fn rejects_codex_calls_for_unknown_tools() {
        let params = permission(
            json!({
                "toolCallId": "c6",
                "title": "Approve MCP tool call",
                "kind": "other",
                "rawInput": {
                    "request": {
                        "message": "Allow the tomatodesk MCP server to run tool \"delete_everything\"?"
                    }
                }
            }),
            allow_options(),
        );
        let reply = reply_to_agent_request(json!(14), METHOD_SESSION_REQUEST_PERMISSION, &params);
        assert_eq!(outcome(&reply)["outcome"], "cancelled");
    }

    /// 工具名必须是独立词：`search_workstation_v2` 不能靠前缀混过去。
    #[test]
    fn tool_names_must_match_whole_words() {
        let params = permission(
            json!({"toolCallId": "c7", "title": "search_workstation_v2", "kind": "other"}),
            allow_options(),
        );
        let reply = reply_to_agent_request(json!(15), METHOD_SESSION_REQUEST_PERMISSION, &params);
        assert_eq!(outcome(&reply)["outcome"], "cancelled");
    }

    /// 写类调用永远拒绝，哪怕标题里带了工具名。
    #[test]
    fn rejects_write_calls() {
        let params = permission(
            json!({"toolCallId": "c2", "title": "写入配置", "kind": "edit"}),
            allow_options(),
        );
        let reply = reply_to_agent_request(json!(8), METHOD_SESSION_REQUEST_PERMISSION, &params);
        assert_eq!(outcome(&reply)["outcome"], "cancelled");
    }

    /// ACP 标成 `read` 的调用也放行：沙箱是空目录，读不到用户文件。
    #[test]
    fn approves_acp_reads() {
        let params = permission(
            json!({"toolCallId": "c3", "title": "读取目录", "kind": "read"}),
            allow_options(),
        );
        let reply = reply_to_agent_request(json!(9), METHOD_SESSION_REQUEST_PERMISSION, &params);
        assert_eq!(outcome(&reply)["outcome"], "selected");
    }

    /// 没有 allow 类选项时不能瞎选一个：那等于把 `reject` 当成同意。
    #[test]
    fn does_not_select_a_reject_option() {
        let params = permission(
            json!({"toolCallId": "c4", "title": "search_workstation", "kind": "other"}),
            json!([{"optionId": "no", "name": "拒绝", "kind": "reject_once"}]),
        );
        let reply = reply_to_agent_request(json!(10), METHOD_SESSION_REQUEST_PERMISSION, &params);
        assert_eq!(outcome(&reply)["outcome"], "cancelled");
    }

    /// 缺 `toolCall` 的畸形请求按拒绝处理，不能 panic。
    #[test]
    fn malformed_request_is_rejected() {
        let reply =
            reply_to_agent_request(json!(11), METHOD_SESSION_REQUEST_PERMISSION, &json!({}));
        assert_eq!(outcome(&reply)["outcome"], "cancelled");
    }

    /// 不认识的请求要明确报「没有这个方法」，而不是让 harness 干等。
    #[test]
    fn unknown_method_reports_not_found() {
        let reply = reply_to_agent_request(json!(12), "fs/read_text_file", &json!({}));
        let frame: Value = serde_json::from_str(reply.trim()).expect("合法 JSON");
        assert_eq!(frame["error"]["code"], -32601);
    }

    #[test]
    fn resolve_rejects_empty_command() {
        assert!(resolve_program("   ").is_none());
        assert!(resolve_program("tomatodesk-definitely-not-installed").is_none());
    }

    /// 带分隔符的路径按文件处理：存在即命中，不存在就是没装，不能悄悄去 PATH 找别的同名程序。
    #[test]
    fn resolve_treats_paths_as_paths() {
        let executable = std::env::current_exe().expect("自身路径");
        assert_eq!(
            resolve_program(&executable.to_string_lossy()),
            Some(executable)
        );
        assert!(resolve_program("C:/definitely/not/here/harness.exe").is_none());
    }

    /// Windows 上 `npx` 只有 `npx.cmd`：不补扩展名就永远找不到它（M5 的 Codex 全靠这条）。
    #[cfg(windows)]
    #[test]
    fn resolve_fills_in_windows_extensions() {
        let dir = std::env::temp_dir().join(format!("tomatodesk-resolve-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let script = dir.join("probe-harness.cmd");
        std::fs::write(&script, "@echo off\r\n").expect("写脚本");

        assert_eq!(
            resolve_program(&script.to_string_lossy()),
            Some(script.clone())
        );
        // 不写扩展名的裸路径也要命中。
        let bare = dir.join("probe-harness");
        assert_eq!(resolve_program(&bare.to_string_lossy()), Some(script));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 无扩展名的同名文件不能抢先命中。
    ///
    /// `D:\Software\Node.js\` 下 `npx`（sh 脚本）与 `npx.cmd` 并存，原样返回前者会让
    /// harness 启动失败在 `os error 193`，而报错文案指向的是一个「存在」的文件。
    #[cfg(windows)]
    #[test]
    fn resolve_skips_extensionless_files() {
        let dir =
            std::env::temp_dir().join(format!("tomatodesk-resolve-sh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let script = dir.join("probe-harness.cmd");
        std::fs::write(&script, "@echo off\r\n").expect("写脚本");
        let shell_script = dir.join("probe-harness");
        std::fs::write(&shell_script, "#!/bin/sh\nexec node \"$0\"\n").expect("写脚本");

        assert_eq!(
            resolve_program(&shell_script.to_string_lossy()),
            Some(script)
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// `.cmd` 必须经 `cmd.exe /C` 拉起，且注入的 env 要真的进到子进程里。
    ///
    /// 这条同时锁两件事：`CreateProcess` 不能直接执行批处理；`envs` 不清空父环境
    /// 也能覆盖同名变量。
    #[cfg(windows)]
    #[tokio::test]
    async fn spawn_runs_batch_files_and_injects_env() {
        let dir = std::env::temp_dir().join(format!("tomatodesk-spawn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let script = dir.join("probe-harness.cmd");
        std::fs::write(
            &script,
            "@echo off\r\n>&2 echo VAR=%TOMATODESK_TEST_VAR%\r\nping -n 10 127.0.0.1 >nul\r\n",
        )
        .expect("写脚本");

        let env = vec![(
            "TOMATODESK_TEST_VAR".to_owned(),
            "expected-value".to_owned(),
        )];
        let spawned = spawn(&script.to_string_lossy(), &[], &dir.join("sandbox"), &env)
            .await
            .expect("批处理能被拉起");

        let mut seen = false;
        for _ in 0..40 {
            if spawned
                .process
                .stderr_tail()
                .iter()
                .any(|line| line.contains("expected-value"))
            {
                seen = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        spawned.process.kill();
        assert!(
            seen,
            "env 没传进子进程；stderr={:?}",
            spawned.process.stderr_tail()
        );

        std::fs::remove_dir_all(&dir).ok();
    }
}
