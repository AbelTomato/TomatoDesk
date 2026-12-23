//! MCP 网关：主进程内的回环 HTTP 服务，写工具的唯一入口。
//!
//! `--mcp-stdio` 子进程只持有一次性会话令牌，写工具调用经 `127.0.0.1` 回到这里：
//! 令牌鉴权 → 工具白名单 → 参数校验 → 生成审批单并等待用户决策 → 经统一用例
//! `application::tasks::create_task` 写入并回填结果。读取工具不经过这里，仍由
//! 子进程直读 SQLite；即使子进程被攻破，能做的写操作也只有这里放行的白名单。
//!
//! 传输层是最小 HTTP/1.1（一个请求一条连接），不引新 crate：网关只服务本机子进程。

use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use uuid::Uuid;

use crate::{
    application::approval::{ApprovalCenter, ApprovalDecision},
    domain::{ApprovalSource, NewApprovalRequest, SideEffect},
    infrastructure::db::Database,
};

/// 写工具白名单。首版只有 `create_task`；新增写工具必须同时在这里登记。
const WRITE_TOOLS: &[&str] = &["create_task"];
/// 请求体上限：写工具的入参都很小，超过这个尺寸直接判坏请求。
const MAX_REQUEST_BYTES: usize = 256 * 1024;
/// 请求头上限，防止对端一直不发完头部。
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_TASK_TITLE_CHARS: usize = 512;
const MAX_TASK_NOTE_CHARS: usize = 16_384;
/// 审批条标题里最多展示多少个字的待办标题。
const TITLE_PREVIEW_CHARS: usize = 60;

/// 下发给某个会话实例的连接信息：回环地址与一次性令牌。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayEndpoint {
    pub url: String,
    pub token: String,
}

#[derive(Debug, Clone)]
struct SessionGrant {
    conversation_id: String,
    session_id: Option<String>,
}

pub struct McpGateway {
    database: Database,
    approvals: Arc<ApprovalCenter>,
    port: u16,
    grants: Mutex<HashMap<String, SessionGrant>>,
}

impl McpGateway {
    /// 绑定 `127.0.0.1` 的临时端口并开始接受连接。
    pub async fn start(
        database: Database,
        approvals: Arc<ApprovalCenter>,
    ) -> io::Result<Arc<Self>> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let gateway = Arc::new(Self {
            database,
            approvals,
            port,
            grants: Mutex::new(HashMap::new()),
        });
        let accepting = Arc::clone(&gateway);
        tokio::spawn(async move { accepting.accept_loop(listener).await });
        Ok(gateway)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// 为会话实例签发一次性令牌。同一会话重建时旧令牌立即失效。
    pub fn register(&self, conversation_id: &str) -> GatewayEndpoint {
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let mut grants = self.grants.lock().unwrap_or_else(PoisonError::into_inner);
        grants.retain(|_, grant| grant.conversation_id != conversation_id);
        grants.insert(
            token.clone(),
            SessionGrant {
                conversation_id: conversation_id.to_owned(),
                session_id: None,
            },
        );
        GatewayEndpoint {
            url: format!("http://127.0.0.1:{}", self.port),
            token,
        }
    }

    /// `session/new` 返回后补上 ACP 会话 id，供审批单留痕与按会话过期。
    pub fn attach_session(&self, token: &str, session_id: &str) {
        let mut grants = self.grants.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(grant) = grants.get_mut(token) {
            grant.session_id = Some(session_id.to_owned());
        }
    }

    /// 只收回这一枚令牌：旧进程晚退时不能误伤同会话新建实例的令牌。
    pub fn revoke_token(&self, token: &str) -> bool {
        let mut grants = self.grants.lock().unwrap_or_else(PoisonError::into_inner);
        grants.remove(token).is_some()
    }

    /// 收回某会话的全部令牌；返回收回的数量。
    pub fn revoke_conversation(&self, conversation_id: &str) -> usize {
        let mut grants = self.grants.lock().unwrap_or_else(PoisonError::into_inner);
        let before = grants.len();
        grants.retain(|_, grant| grant.conversation_id != conversation_id);
        before - grants.len()
    }

    async fn accept_loop(self: Arc<Self>, listener: TcpListener) {
        loop {
            match listener.accept().await {
                Ok((stream, _peer)) => {
                    let gateway = Arc::clone(&self);
                    tokio::spawn(async move { gateway.serve(stream).await });
                }
                Err(error) => {
                    eprintln!("[tomatodesk-mcp-gateway] accept 失败：{error}");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }
    }

    async fn serve(self: Arc<Self>, mut stream: TcpStream) {
        let response = match read_request(&mut stream).await {
            Ok(Some(request)) => self.dispatch(&request).await,
            Ok(None) => HttpResponse::json(400, json!({ "error": "无法解析请求" })),
            Err(_) => HttpResponse::json(400, json!({ "error": "无法读取请求" })),
        };
        let _ = write_response(&mut stream, &response).await;
        let _ = stream.shutdown().await;
    }

    async fn dispatch(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" || request.path != "/tool" {
            return HttpResponse::json(404, json!({ "error": "not found" }));
        }
        let Some(token) = bearer_token(&request.headers) else {
            return HttpResponse::json(401, json!({ "error": "缺少会话令牌" }));
        };
        let grant = {
            self.grants
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(token)
                .cloned()
        };
        let Some(grant) = grant else {
            return HttpResponse::json(401, json!({ "error": "会话令牌无效或已失效" }));
        };

        let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
            return HttpResponse::json(400, json!({ "error": "请求体不是合法 JSON" }));
        };
        let name = body.get("name").and_then(Value::as_str).unwrap_or("");
        if !is_write_tool(name) {
            return HttpResponse::json(
                403,
                json!({ "error": format!("工具不在写白名单内：{name}") }),
            );
        }
        let arguments = body.get("arguments").cloned().unwrap_or_else(|| json!({}));
        match name {
            "create_task" => self.create_task(&grant, arguments).await,
            _ => HttpResponse::json(
                403,
                json!({ "error": format!("工具不在写白名单内：{name}") }),
            ),
        }
    }

    async fn create_task(&self, grant: &SessionGrant, arguments: Value) -> HttpResponse {
        // Tool 执行层校验：参数不合法直接回工具错误，不生成审批单，免得用户替模型改参数。
        let input = match validate_create_task(&arguments) {
            Ok(input) => input,
            Err(message) => return HttpResponse::tool_error(message),
        };
        let draft = NewApprovalRequest {
            conversation_id: grant.conversation_id.clone(),
            session_id: grant.session_id.clone(),
            source: ApprovalSource::McpTool,
            tool_name: "create_task".into(),
            title: approval_title(&input.title),
            arguments_json: arguments.to_string(),
            side_effect: SideEffect::Write,
            // 有效期由审批中心统一设定，这里占位。
            ttl_secs: 0,
        };
        let (request, receiver) = match self.approvals.request(draft) {
            Ok(pair) => pair,
            Err(error) => return HttpResponse::tool_error(format!("生成审批单失败：{error}")),
        };
        let decision = receiver.await.unwrap_or(ApprovalDecision::Expired);
        match decision {
            ApprovalDecision::Approved => self.commit_create_task(&request.id, input),
            ApprovalDecision::Rejected => {
                HttpResponse::tool_error("用户拒绝了这个操作，未写入任何数据。")
            }
            ApprovalDecision::Expired => {
                HttpResponse::tool_error("审批已过期或会话已结束，未写入任何数据。")
            }
        }
    }

    fn commit_create_task(&self, approval_id: &str, input: CreateTaskArgs) -> HttpResponse {
        match crate::application::tasks::create_task(&self.database, input.title, input.note) {
            Ok(task) => {
                let summary = json!({
                    "taskId": task.id,
                    "title": task.title,
                    "status": task.status,
                });
                if let Err(error) = self
                    .approvals
                    .record_result(approval_id, &summary.to_string())
                {
                    eprintln!("[tomatodesk-mcp-gateway] 记录审批结果失败：{error}");
                }
                // 待办已入库，通知界面刷新主导航角标与待办列表。
                self.approvals.notify_data_changed();
                HttpResponse::tool_ok(format!("已创建待办「{}」（id：{}）", task.title, task.id))
            }
            Err(error) => {
                let summary = json!({ "error": error.to_string() });
                let _ = self
                    .approvals
                    .record_result(approval_id, &summary.to_string());
                HttpResponse::tool_error(format!("创建待办失败：{error}"))
            }
        }
    }
}

fn is_write_tool(name: &str) -> bool {
    WRITE_TOOLS.contains(&name)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateTaskArgs {
    title: String,
    #[serde(default)]
    note: Option<String>,
}

/// 与命令层 `CreateTaskInput::validate` 同一套规则与文案。
fn validate_create_task(arguments: &Value) -> Result<CreateTaskArgs, String> {
    let args: CreateTaskArgs =
        serde_json::from_value(arguments.clone()).map_err(|error| format!("参数无效：{error}"))?;
    let title = args.title.trim();
    if title.is_empty() {
        return Err("title cannot be empty".into());
    }
    if title.chars().count() > MAX_TASK_TITLE_CHARS {
        return Err(format!(
            "title cannot exceed {MAX_TASK_TITLE_CHARS} characters"
        ));
    }
    let note = match args.note.as_deref().map(str::trim) {
        Some(note) if !note.is_empty() => {
            if note.chars().count() > MAX_TASK_NOTE_CHARS {
                return Err(format!(
                    "note cannot exceed {MAX_TASK_NOTE_CHARS} characters"
                ));
            }
            Some(note.to_owned())
        }
        _ => None,
    };
    Ok(CreateTaskArgs {
        title: title.to_owned(),
        note,
    })
}

/// 审批条标题：带上待办标题，太长时截断。
fn approval_title(title: &str) -> String {
    if title.chars().count() <= TITLE_PREVIEW_CHARS {
        return format!("新建待办「{title}」");
    }
    let preview: String = title.chars().take(TITLE_PREVIEW_CHARS).collect();
    format!("新建待办「{preview}…」")
}

struct HttpRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

struct HttpResponse {
    status: u16,
    body: Value,
}

impl HttpResponse {
    fn json(status: u16, body: Value) -> Self {
        Self { status, body }
    }

    fn tool_ok(text: String) -> Self {
        Self::json(200, json!({ "text": text, "isError": false }))
    }

    fn tool_error(text: impl Into<String>) -> Self {
        Self::json(200, json!({ "text": text.into(), "isError": true }))
    }
}

fn bearer_token(headers: &HashMap<String, String>) -> Option<&str> {
    let value = headers.get("authorization")?;
    let token = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))?
        .trim();
    (!token.is_empty()).then_some(token)
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

async fn read_request(stream: &mut TcpStream) -> io::Result<Option<HttpRequest>> {
    let mut buffer = Vec::with_capacity(4096);
    let header_end = loop {
        if let Some(position) = find_header_end(&buffer) {
            break position;
        }
        if buffer.len() > MAX_HEADER_BYTES {
            return Ok(None);
        }
        let mut chunk = [0_u8; 4096];
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Ok(None);
        }
        buffer.extend_from_slice(&chunk[..read]);
    };

    let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let Some(request_line) = lines.next() else {
        return Ok(None);
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > MAX_REQUEST_BYTES {
        return Ok(None);
    }
    let mut body = buffer[header_end + 4..].to_vec();
    while body.len() < content_length {
        let mut chunk = [0_u8; 4096];
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(content_length);
    Ok(Some(HttpRequest {
        method,
        path,
        headers,
        body,
    }))
}

async fn write_response(stream: &mut TcpStream, response: &HttpResponse) -> io::Result<()> {
    let body = response.body.to_string();
    let reason = match response.status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Internal Server Error",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        response.status,
        reason,
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.flush().await
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use crate::{
        application::agent::{EventSink, StreamHub},
        domain::agent::StreamBatch,
    };

    use super::*;

    struct CollectingSink {
        batches: StdMutex<Vec<StreamBatch>>,
    }

    impl EventSink for CollectingSink {
        fn emit(&self, batch: &StreamBatch) {
            self.batches.lock().unwrap().push(batch.clone());
        }
    }

    fn database() -> Database {
        let database = Database::in_memory().unwrap();
        database.migrate().unwrap();
        database
    }

    async fn gateway(database: Database) -> (Arc<McpGateway>, Arc<ApprovalCenter>) {
        let sink = Arc::new(CollectingSink {
            batches: StdMutex::new(Vec::new()),
        });
        let hub = StreamHub::start_in_current_runtime(sink);
        let approvals =
            Arc::new(ApprovalCenter::new(database.clone(), hub).with_ttl(Duration::from_secs(300)));
        let gateway = McpGateway::start(database, Arc::clone(&approvals))
            .await
            .unwrap();
        (gateway, approvals)
    }

    fn request(token: Option<&str>, body: Value) -> HttpRequest {
        let mut headers = HashMap::new();
        if let Some(token) = token {
            headers.insert("authorization".into(), format!("Bearer {token}"));
        }
        HttpRequest {
            method: "POST".into(),
            path: "/tool".into(),
            headers,
            body: body.to_string().into_bytes(),
        }
    }

    async fn wait_pending(approvals: &ApprovalCenter, conversation_id: &str) -> String {
        for _ in 0..200 {
            if let Some(request) = approvals
                .pending(Some(conversation_id))
                .unwrap()
                .into_iter()
                .next()
            {
                return request.id;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("审批单没有出现");
    }

    #[tokio::test]
    async fn missing_or_unknown_token_is_unauthorized() {
        let (gateway, _approvals) = gateway(database()).await;
        let body = json!({ "name": "create_task", "arguments": { "title": "x" } });
        assert_eq!(
            gateway.dispatch(&request(None, body.clone())).await.status,
            401
        );
        assert_eq!(
            gateway.dispatch(&request(Some("bogus"), body)).await.status,
            401
        );
    }

    #[tokio::test]
    async fn revoked_token_is_unauthorized() {
        let (gateway, _approvals) = gateway(database()).await;
        let endpoint = gateway.register("c1");
        gateway.revoke_token(&endpoint.token);
        let response = gateway
            .dispatch(&request(
                Some(&endpoint.token),
                json!({ "name": "create_task", "arguments": { "title": "x" } }),
            ))
            .await;
        assert_eq!(response.status, 401);
    }

    #[tokio::test]
    async fn tools_outside_whitelist_are_forbidden() {
        let (gateway, _approvals) = gateway(database()).await;
        let endpoint = gateway.register("c1");
        let response = gateway
            .dispatch(&request(
                Some(&endpoint.token),
                json!({ "name": "delete_everything", "arguments": {} }),
            ))
            .await;
        assert_eq!(response.status, 403);
        assert!(response.body["error"].as_str().unwrap().contains("白名单"));
    }

    #[tokio::test]
    async fn invalid_arguments_are_tool_errors_without_approval() {
        let (gateway, approvals) = gateway(database()).await;
        let endpoint = gateway.register("c1");
        for arguments in [
            json!({}),
            json!({ "title": "   " }),
            json!({ "title": "x", "extra": 1 }),
            json!({ "title": "x".repeat(MAX_TASK_TITLE_CHARS + 1) }),
        ] {
            let response = gateway
                .dispatch(&request(
                    Some(&endpoint.token),
                    json!({ "name": "create_task", "arguments": arguments }),
                ))
                .await;
            assert_eq!(response.status, 200);
            assert_eq!(response.body["isError"], true);
        }
        assert!(approvals.pending(None).unwrap().is_empty());
    }

    #[tokio::test]
    async fn approved_create_task_writes_once_and_records_result() {
        let database = database();
        let (gateway, approvals) = gateway(database.clone()).await;
        let endpoint = gateway.register("c1");
        gateway.attach_session(&endpoint.token, "s1");
        let gateway_task = {
            let gateway = Arc::clone(&gateway);
            let request = request(
                Some(&endpoint.token),
                json!({ "name": "create_task", "arguments": { "title": " 整理周报 ", "note": "周五前" } }),
            );
            tokio::spawn(async move { gateway.dispatch(&request).await })
        };

        let id = wait_pending(&approvals, "c1").await;
        let pending = approvals.get(&id).unwrap().unwrap();
        assert_eq!(pending.session_id.as_deref(), Some("s1"));
        assert_eq!(pending.title, "新建待办「整理周报」");
        assert_eq!(pending.side_effect, SideEffect::Write);

        approvals.decide(&id, true).unwrap();
        let response = gateway_task.await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body["isError"], false);
        assert!(response.body["text"].as_str().unwrap().contains("整理周报"));

        let tasks = database.tasks().counts().unwrap();
        assert_eq!(tasks.all, 1);
        let created = database
            .tasks()
            .page(&crate::domain::TaskPageQuery {
                status: None,
                cursor: None,
                limit: 50,
            })
            .unwrap();
        assert_eq!(created.tasks[0].title, "整理周报");
        assert_eq!(created.tasks[0].note.as_deref(), Some("周五前"));
        let stored = approvals.get(&id).unwrap().unwrap();
        assert_eq!(stored.status, crate::domain::ApprovalStatus::Approved);
        assert!(stored.result_json.unwrap().contains("taskId"));
    }

    #[tokio::test]
    async fn rejected_create_task_writes_nothing() {
        let database = database();
        let (gateway, approvals) = gateway(database.clone()).await;
        let endpoint = gateway.register("c1");
        let gateway_task = {
            let gateway = Arc::clone(&gateway);
            let request = request(
                Some(&endpoint.token),
                json!({ "name": "create_task", "arguments": { "title": "整理周报" } }),
            );
            tokio::spawn(async move { gateway.dispatch(&request).await })
        };
        let id = wait_pending(&approvals, "c1").await;
        approvals.decide(&id, false).unwrap();
        let response = gateway_task.await.unwrap();
        assert_eq!(response.body["isError"], true);
        assert_eq!(database.tasks().counts().unwrap().all, 0);
    }

    #[tokio::test]
    async fn expired_approval_writes_nothing() {
        let database = database();
        let (gateway, approvals) = gateway(database.clone()).await;
        let endpoint = gateway.register("c1");
        gateway.attach_session(&endpoint.token, "s1");
        let gateway_task = {
            let gateway = Arc::clone(&gateway);
            let request = request(
                Some(&endpoint.token),
                json!({ "name": "create_task", "arguments": { "title": "整理周报" } }),
            );
            tokio::spawn(async move { gateway.dispatch(&request).await })
        };
        let _id = wait_pending(&approvals, "c1").await;
        approvals.expire_session("c1", "s1").unwrap();
        let response = gateway_task.await.unwrap();
        assert_eq!(response.body["isError"], true);
        assert!(response.body["text"].as_str().unwrap().contains("过期"));
        assert_eq!(database.tasks().counts().unwrap().all, 0);
    }

    #[tokio::test]
    async fn only_approved_write_notifies_data_changed() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let database = database();
        let sink = Arc::new(CollectingSink {
            batches: StdMutex::new(Vec::new()),
        });
        let hub = StreamHub::start_in_current_runtime(sink);
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let approvals = Arc::new(
            ApprovalCenter::new(database.clone(), hub)
                .with_ttl(Duration::from_secs(300))
                .with_data_notifier(Arc::new(move || {
                    counter.fetch_add(1, Ordering::SeqCst);
                })),
        );
        let gateway = McpGateway::start(database, Arc::clone(&approvals))
            .await
            .unwrap();
        let endpoint = gateway.register("c1");

        let approved = {
            let gateway = Arc::clone(&gateway);
            let request = request(
                Some(&endpoint.token),
                json!({ "name": "create_task", "arguments": { "title": "通知测试" } }),
            );
            tokio::spawn(async move { gateway.dispatch(&request).await })
        };
        let id = wait_pending(&approvals, "c1").await;
        approvals.decide(&id, true).unwrap();
        assert_eq!(approved.await.unwrap().body["isError"], false);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let rejected = {
            let gateway = Arc::clone(&gateway);
            let request = request(
                Some(&endpoint.token),
                json!({ "name": "create_task", "arguments": { "title": "不通知" } }),
            );
            tokio::spawn(async move { gateway.dispatch(&request).await })
        };
        let id = wait_pending(&approvals, "c1").await;
        approvals.decide(&id, false).unwrap();
        assert_eq!(rejected.await.unwrap().body["isError"], true);
        assert_eq!(calls.load(Ordering::SeqCst), 1, "拒绝不写入也不通知");
    }

    #[tokio::test]
    async fn loopback_http_round_trip() {
        let (gateway, approvals) = gateway(database()).await;
        let endpoint = gateway.register("c1");
        let port = gateway.port();
        let reader = tokio::spawn(async move {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let payload =
                json!({ "name": "create_task", "arguments": { "title": "x" } }).to_string();
            let raw = format!(
                "POST /tool HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                endpoint.token,
                payload.len(),
                payload
            );
            stream.write_all(raw.as_bytes()).await.unwrap();
            let mut response = Vec::new();
            stream.read_to_end(&mut response).await.unwrap();
            String::from_utf8_lossy(&response).into_owned()
        });
        let id = wait_pending(&approvals, "c1").await;
        approvals.decide(&id, true).unwrap();
        let text = reader.await.unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK"), "{text}");
        assert!(text.contains("\"isError\":false"));
    }
}
