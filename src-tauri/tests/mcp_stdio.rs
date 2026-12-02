//! 真起 `tomatodesk --mcp-stdio` 子进程，走完整的 stdio 握手。
//!
//! 单测直接调 `handle_line`，验证不到三件事：stdout 只有协议帧、子进程能只读打开
//! 同一份库、开关改动跨进程可见。这三件恰好是集成时最容易坏、又最难从报错里看出来的。
//!
//! 用例自己写库、再让子进程读，所以哨兵数据都是真的落盘过的，不是构造出来的值。

use std::{
    fs::File,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

use serde_json::{Value, json};
use tomatodesk_lib::{
    domain::{
        CaptureKind, EnrichState, NewCapture, NewInboxMessage, NewSyncRun, NewTask, SyncRun,
        SyncRunStatus,
        agent::{DATA_SCOPES_KEY, DataScopes},
    },
    infrastructure::db::Database,
};

/// 落进库里的敏感值。它们只该出现在「本来就是详情」的工具结果里。
const CAPTURE_BODY: &str = "SECRET_CAPTURE_BODY";
const MAIL_BODY: &str = "SECRET_MAIL_BODY";
const EXTERNAL_ID: &str = "SECRET_EXTERNAL_ID";
const SOURCE_CONFIG: &str = "SECRET_SOURCE_CONFIG";
const INBOX_PAYLOAD: &str = "SECRET_INBOX_PAYLOAD";
const SYNC_ERROR: &str = "SECRET_SYNC_ERROR";

/// F4 冻结的十个工具，顺序也要对：M4 的 Agent 侧按这份清单比对。
const FROZEN_TOOLS: [&str; 10] = [
    "workstation_overview",
    "search_workstation",
    "list_captures",
    "get_capture",
    "list_tasks",
    "list_inbox",
    "get_inbox_message",
    "list_repos",
    "get_thread",
    "get_recent_activity",
];

// ---------------------------------------------------------------- 夹具

/// 每个测试一份独立的临时库：并行跑不会互相踩，也不会碰真实的 `%APPDATA%`。
struct Fixture {
    dir: PathBuf,
    database: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir =
            std::env::temp_dir().join(format!("tomatodesk-mcp-stdio-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        Self {
            database: dir.join("tomatodesk.db"),
            dir,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // 尽力而为：Windows 上子进程刚退出时句柄可能还没释放完。
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Seeded {
    capture_id: String,
    message_id: String,
}

/// 建库、迁移、写入带哨兵的数据。返回详情工具要用的两个 id。
fn seed(database: &Path) -> Seeded {
    let db = Database::open(database).expect("建库并迁移");

    let capture = db
        .captures()
        .create(NewCapture {
            kind: CaptureKind::Note,
            source: "quick_capture".into(),
            url: None,
            title: Some("发布检查单".into()),
            summary: Some("三条待办".into()),
            note: None,
            body: Some(format!("{CAPTURE_BODY}：正文只在详情里出现。")),
            repo_id: None,
            label_source: None,
            enrich_state: EnrichState::Skipped,
        })
        .expect("建随记");

    db.tasks()
        .create(NewTask {
            title: "跑 stdio 集成测试".into(),
            note: Some("覆盖十个工具".into()),
            origin_kind: None,
            origin_id: None,
        })
        .expect("建待办");

    let source = db.inbox_sources().ensure_manual().expect("收件箱来源");
    db.inbox_sources()
        .save_config(&source.id, &json!({ "secret": SOURCE_CONFIG }).to_string())
        .expect("来源配置");

    let ingested = db
        .inbox_messages()
        .ingest(NewInboxMessage {
            source_id: source.id,
            external_id: EXTERNAL_ID.into(),
            external_updated_at: None,
            category: "mention".into(),
            title: "有人在 PR 里提到你".into(),
            summary: Some("看一下这个改动".into()),
            body: Some(format!("{MAIL_BODY}：邮件正文默认可见，可关。")),
            url: Some("https://example.com/notifications/1".into()),
            actor: Some("someone".into()),
            occurred_at: Some("2026-12-02T00:30:00.000Z".into()),
            related_kind: None,
            related_id: None,
            payload_json: Some(json!({ "secret": INBOX_PAYLOAD }).to_string()),
        })
        .expect("收件箱消息");

    let run = db
        .sync_runs()
        .create(NewSyncRun {
            source: "github".into(),
            started_at: "2026-12-02T00:00:00.000Z".into(),
        })
        .expect("同步记录");
    db.sync_runs()
        .update(&SyncRun {
            status: SyncRunStatus::Failed,
            finished_at: Some("2026-12-02T00:00:05.000Z".into()),
            // 上游返回的原文里常有令牌与路径，工具只该报状态，不该带 error。
            error: Some(SYNC_ERROR.into()),
            ..run
        })
        .expect("同步失败记录");

    Seeded {
        capture_id: capture.id,
        message_id: ingested.message.id,
    }
}

// ---------------------------------------------------------------- 子进程

struct ToolReply {
    is_error: bool,
    text: String,
}

impl ToolReply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text)
            .unwrap_or_else(|error| panic!("工具结果是合法 JSON：{error}\n{}", self.text))
    }
}

/// stdio 上的 MCP 客户端。一行一帧，一问一答。
struct StdioServer {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    stderr_path: PathBuf,
    next_id: u64,
}

impl StdioServer {
    fn spawn(database: &Path, dir: &Path) -> Self {
        let stderr_path = dir.join("mcp-stderr.log");
        let stderr = File::create(&stderr_path).expect("建 stderr 文件");
        let mut child = Command::new(env!("CARGO_BIN_EXE_tomatodesk"))
            .arg("--mcp-stdio")
            .env("TOMATODESK_DB_PATH", database)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // 子进程的日志走文件：`Stdio::piped` 但没人读，写满缓冲区会把它卡死。
            .stderr(Stdio::from(stderr))
            .spawn()
            .expect("起 mcp 子进程");
        let stdin = child.stdin.take().expect("拿到 stdin");
        let stdout = BufReader::new(child.stdout.take().expect("拿到 stdout"));
        let mut server = Self {
            child,
            stdin,
            stdout,
            stderr_path,
            next_id: 0,
        };
        server.handshake();
        server
    }

    /// `initialize` 是协议要求的第一步；不接受它就不该往下走。
    fn handshake(&mut self) {
        let result = self.call(
            "initialize",
            json!({ "protocolVersion": 1, "clientCapabilities": {} }),
        );
        assert!(
            result.get("protocolVersion").is_some(),
            "initialize 要回协议版本：{result}"
        );
        // 通知没有 id，不回包：直接写，不要读。
        writeln!(
            self.stdin,
            "{}",
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
        )
        .expect("写通知");
        self.stdin.flush().expect("flush 通知");
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        writeln!(
            self.stdin,
            "{}",
            json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
        )
        .expect("写入请求");
        self.stdin.flush().expect("flush 请求");

        let mut line = String::new();
        let read = self.stdout.read_line(&mut line).expect("读取响应");
        assert!(read > 0, "子进程没有回包：{}", self.stderr());
        let response: Value = serde_json::from_str(line.trim()).unwrap_or_else(|error| {
            panic!(
                "stdout 混入了非协议内容（{error}）：{line}{}",
                self.stderr()
            )
        });
        assert_eq!(response["id"], json!(id), "回包 id 对不上：{response}");
        // 失败一律走 `isError`，JSON-RPC 层只报协议错误。
        assert!(
            response.get("error").is_none(),
            "{method} 回了 JSON-RPC 错误：{}",
            response["error"]
        );
        response["result"].clone()
    }

    fn tool_names(&mut self) -> Vec<String> {
        let result = self.call("tools/list", json!({}));
        let tools = result["tools"].as_array().unwrap_or_else(|| {
            panic!("tools/list 没有 tools 数组：{result}");
        });
        tools
            .iter()
            .map(|tool| tool["name"].as_str().expect("工具要有名字").to_owned())
            .collect()
    }

    fn tool(&mut self, name: &str, arguments: Value) -> ToolReply {
        let result = self.call(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        );
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{name} 的 content[0].text 不是字符串：{result}"))
            .to_owned();
        ToolReply {
            is_error: result["isError"].as_bool().unwrap_or(false),
            text,
        }
    }

    /// 十个工具各调一次。详情工具用列表里返回的 id，不用构造值。
    fn call_every_tool(&mut self) -> Vec<(&'static str, ToolReply)> {
        let mut results = Vec::with_capacity(FROZEN_TOOLS.len());

        results.push((
            "workstation_overview",
            self.tool("workstation_overview", json!({})),
        ));
        results.push((
            "search_workstation",
            self.tool("search_workstation", json!({ "query": "发布" })),
        ));

        let captures = self.tool("list_captures", json!({}));
        let capture_id = captures
            .json()
            .pointer("/items/0/id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .expect("种下的随记应当出现在列表首条");
        results.push(("list_captures", captures));
        results.push((
            "get_capture",
            self.tool("get_capture", json!({ "id": capture_id })),
        ));

        results.push(("list_tasks", self.tool("list_tasks", json!({}))));

        let inbox = self.tool("list_inbox", json!({}));
        let message_id = inbox
            .json()
            .pointer("/items/0/id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .expect("种下的消息应当出现在列表首条");
        results.push(("list_inbox", inbox));
        results.push((
            "get_inbox_message",
            self.tool("get_inbox_message", json!({ "id": message_id })),
        ));

        results.push(("list_repos", self.tool("list_repos", json!({}))));
        // 仓库域没有种数据：详情走「找不到」分支，顺带验证错误也是 `isError` + 中文说明。
        results.push((
            "get_thread",
            self.tool("get_thread", json!({ "id": "no-such-thread" })),
        ));

        results.push((
            "get_recent_activity",
            self.tool("get_recent_activity", json!({})),
        ));

        results
    }

    fn stderr(&self) -> String {
        std::fs::read_to_string(&self.stderr_path).unwrap_or_default()
    }
}

impl Drop for StdioServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 直接改库里的开关，模拟设置页保存。
///
/// 父进程与子进程各持一个连接，子进程是只读的：这里写、那边下一次查询就能读到，
/// 正是「保存即生效」要验证的路径。
fn save_scopes(database: &Path, scopes: DataScopes) {
    let db = Database::open(database).expect("打开库写开关");
    db.settings()
        .set(DATA_SCOPES_KEY, &scopes.to_json())
        .expect("写开关");
}

// ---------------------------------------------------------------- 用例

#[test]
fn tools_list_exposes_the_frozen_ten_in_order() {
    let fixture = Fixture::new();
    seed(&fixture.database);
    let mut server = StdioServer::spawn(&fixture.database, &fixture.dir);

    assert_eq!(server.tool_names(), FROZEN_TOOLS.to_vec());
}

#[test]
fn every_tool_answers_over_stdio() {
    let fixture = Fixture::new();
    seed(&fixture.database);
    let mut server = StdioServer::spawn(&fixture.database, &fixture.dir);

    for (name, reply) in server.call_every_tool() {
        if name == "get_thread" {
            assert!(reply.is_error, "找不到线程时应当是错误结果：{}", reply.text);
            assert!(
                reply.text.contains("没有找到 id 为 no-such-thread 的线程"),
                "错误要能读懂：{}",
                reply.text
            );
            continue;
        }
        assert!(!reply.is_error, "{name} 不该失败：{}", reply.text);
        // 成功结果必须是合法 JSON 对象，不是拼出来的字符串。
        let value = reply.json();
        assert!(value.is_object(), "{name} 的 results 要是对象：{value}");
    }
}

#[test]
fn disabling_a_scope_hides_its_tools_and_rejects_calls() {
    let fixture = Fixture::new();
    seed(&fixture.database);
    save_scopes(
        &fixture.database,
        DataScopes {
            tasks: false,
            ..DataScopes::default()
        },
    );
    let mut server = StdioServer::spawn(&fixture.database, &fixture.dir);

    let names = server.tool_names();
    assert!(
        !names.contains(&"list_tasks".to_owned()),
        "关掉待办后不该再列出 list_tasks：{names:?}"
    );
    assert_eq!(names.len(), FROZEN_TOOLS.len() - 1);

    // 旧会话可能拿着旧列表调用：这条路径必须被拦住，且不能带出任何任务内容。
    let reply = server.tool("list_tasks", json!({}));
    assert!(reply.is_error, "{}", reply.text);
    assert!(
        reply.text.contains("数据域已关闭：待办"),
        "错误要说清是哪个域：{}",
        reply.text
    );
    assert!(!reply.text.contains("跑 stdio 集成测试"), "{}", reply.text);
}

#[test]
fn scope_changes_apply_without_restarting_the_server() {
    let fixture = Fixture::new();
    let seeded = seed(&fixture.database);
    let mut server = StdioServer::spawn(&fixture.database, &fixture.dir);
    assert_eq!(server.tool_names().len(), FROZEN_TOOLS.len());

    // 设置页保存的等价动作：子进程还活着，开关在另一侧被改掉。
    save_scopes(
        &fixture.database,
        DataScopes {
            captures: false,
            ..DataScopes::default()
        },
    );

    let names = server.tool_names();
    assert!(
        !names.contains(&"list_captures".to_owned()),
        "改动后的下一次 tools/list 就该少掉随记：{names:?}"
    );
    let reply = server.tool("get_capture", json!({ "id": seeded.capture_id }));
    assert!(reply.is_error, "{}", reply.text);
    assert!(reply.text.contains("数据域已关闭：随记"), "{}", reply.text);
}

#[test]
fn email_body_switch_omits_the_message_body() {
    let fixture = Fixture::new();
    let seeded = seed(&fixture.database);

    // 默认开：正文可见。
    let mut open = StdioServer::spawn(&fixture.database, &fixture.dir);
    let reply = open.tool("get_inbox_message", json!({ "id": seeded.message_id }));
    assert!(!reply.is_error, "{}", reply.text);
    let payload = reply.json();
    assert!(
        payload["body"]
            .as_str()
            .is_some_and(|body| body.contains(MAIL_BODY)),
        "默认应当带正文：{payload}"
    );
    assert!(payload.get("bodyOmitted").is_none());
    drop(open);

    save_scopes(
        &fixture.database,
        DataScopes {
            email_body: false,
            ..DataScopes::default()
        },
    );

    // 关掉后：摘要与标题还在，正文换成显式标记。
    let mut closed = StdioServer::spawn(&fixture.database, &fixture.dir);
    let reply = closed.tool("get_inbox_message", json!({ "id": seeded.message_id }));
    assert!(!reply.is_error, "{}", reply.text);
    let payload = reply.json();
    assert_eq!(payload["bodyOmitted"], json!(true));
    assert!(
        payload.get("body").is_none(),
        "关掉正文后不该再带：{payload}"
    );
    assert_eq!(payload["title"], json!("有人在 PR 里提到你"));
    assert!(!reply.text.contains(MAIL_BODY), "{}", reply.text);
}

/// 白名单哨兵：这些值一个都不许漏。
///
/// `body` 的两处例外是设计如此——`get_capture` 与 `get_inbox_message` 就是用来给正文的，
/// 其余工具（列表、概览、检索、最近活动）一律不带。
#[test]
fn no_sensitive_column_leaks_into_tool_results() {
    let fixture = Fixture::new();
    seed(&fixture.database);
    let mut server = StdioServer::spawn(&fixture.database, &fixture.dir);

    let results = server.call_every_tool();
    let allowed: [(&str, &str); 2] = [
        ("get_capture", CAPTURE_BODY),
        ("get_inbox_message", MAIL_BODY),
    ];

    // 先证明哨兵真的在库里：不然「没漏」可能只是「什么都没返回」。
    for (owner, sentinel) in allowed {
        let reply = results
            .iter()
            .find(|(name, _)| *name == owner)
            .map(|(_, reply)| reply)
            .unwrap_or_else(|| panic!("{owner} 没有结果"));
        assert!(
            reply.text.contains(sentinel),
            "{owner} 本该带出哨兵 {sentinel}，否则这条用例没有证明力：{}",
            reply.text
        );
    }

    for (name, reply) in &results {
        for sentinel in [EXTERNAL_ID, SOURCE_CONFIG, INBOX_PAYLOAD, SYNC_ERROR] {
            assert!(
                !reply.text.contains(sentinel),
                "{name} 的结果里漏了 {sentinel}：{}",
                reply.text
            );
        }
        for (owner, sentinel) in allowed {
            if *name == owner {
                continue;
            }
            assert!(
                !reply.text.contains(sentinel),
                "{name} 不该带正文（{sentinel}）：{}",
                reply.text
            );
        }
        // 内部路径同样不该出现：库路径只用于启动子进程。
        let database_path = fixture.database.to_string_lossy().into_owned();
        assert!(
            !reply.text.contains(&database_path) && !reply.text.contains("TOMATODESK_DB_PATH"),
            "{name} 的结果里出现了库路径：{}",
            reply.text
        );
    }
}

#[test]
fn a_missing_database_is_reported_not_crashed() {
    let fixture = Fixture::new();
    // 不建库：只给一个不存在的路径，子进程应当照常回话。
    let missing = fixture.dir.join("absent.db");
    let mut server = StdioServer::spawn(&missing, &fixture.dir);

    // 库不可用时按全开列出工具，让 harness 自己撞到错误——比空列表更好排查。
    assert_eq!(server.tool_names(), FROZEN_TOOLS.to_vec());
    let reply = server.tool("workstation_overview", json!({}));
    assert!(reply.is_error, "{}", reply.text);
    assert!(
        reply.text.contains("数据库不可用") && reply.text.contains("TOMATODESK_DB_PATH"),
        "错误要说清原因：{}",
        reply.text
    );
}
