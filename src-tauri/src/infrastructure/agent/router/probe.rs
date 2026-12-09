//! Router 探测：判断端口上是「我们的网关」「版本过老的网关」「要令牌的网关」
//! 「别人的进程」，还是根本没人监听。
//!
//! 判定顺序是 F3 冻结物的一部分（规范 §3.3），顺序不能改：
//! `service` → `features` 是否含 `chat` → `/v1/models` 是否 401。
//! 三者任一顺序颠倒，就会把「网关太老」误报成「网关没启动」。
//!
//! 探测只读、无副作用：不 spawn、不改配置、不重启。托管与附着的决定在调用方，
//! 因为「这个实例是不是我拉起来的」不是探测能回答的问题。

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

/// 8787 写死在 Codex Desktop 的 `~/.codex/config.toml` 里，换端口等于要用户改配置。
pub const DEFAULT_PORT: u16 = 8787;
/// 探测预算。本机回环，500ms 已经足够；超时就当「有进程但不响应」，不拖住启动。
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);
/// 超时后的第二次预算。要盖住「慢拒绝」：本机实测连空端口要 **2.05 秒**才回 RST，
/// 500ms 预算必然先到期，把「没人监听」误判成「有进程不响应」。
const SLOW_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouterMode {
    /// 端口空着：Desk 可以自己拉起一个（托管），或让用户先起一个（附着）。
    Absent,
    /// 端口上是 Router，版本够新，可以用。
    Ready,
    /// 端口上是 Router，但 `features` 缺 `chat`——老版本，只有 `/v1/responses`。
    TooOld,
    /// 端口上是 Router，但要求本地令牌而我们手里没有（或不对）。
    TokenRequired,
    /// 端口被别的进程占着：既不空，也不是 Router。
    Foreign,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterStatus {
    pub mode: RouterMode,
    pub port: u16,
    pub version: Option<String>,
    pub instance_id: Option<String>,
    pub pid: Option<u64>,
    /// 客户端可见的模型名（`/v1/models` 的 `data[].id`），供模型选择器直接用。
    pub models: Vec<String>,
    /// 给用户看的一句话：为什么是这个结论。空表示无需解释。
    pub detail: Option<String>,
}

impl RouterStatus {
    fn new(mode: RouterMode, port: u16) -> Self {
        Self {
            mode,
            port,
            version: None,
            instance_id: None,
            pid: None,
            models: Vec::new(),
            detail: None,
        }
    }

    /// 一条「不可用」的状态，给超时这类没有真实探测结果的路径用。
    ///
    /// 与探测结论区分开：`Absent` 表示端口没人监听，这里只是「我们没等到答案」，
    /// 文案由调用方给，界面照常显示。
    pub fn unavailable(port: u16, detail: impl Into<String>) -> Self {
        Self::new(RouterMode::Absent, port).with_detail(detail)
    }

    fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn is_usable(&self) -> bool {
        self.mode == RouterMode::Ready
    }
}

/// `/healthz` 里 Desk 真正会读的字段。`None` 表示这不是 Router。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Health {
    pub version: Option<String>,
    pub instance_id: Option<String>,
    pub pid: Option<u64>,
    pub has_chat: bool,
}

/// `/healthz` 里 `service` 的合法取值。
///
/// Router 0.2.0 把 Cargo 包名从 `tomato-router` 改成 `tomato_router`，`/healthz` 的
/// `service` 跟着变成下划线（`server.rs` 的 `SERVICE_NAME`），旧版本仍是连字符。
/// 两个都要认：只认旧的会让 **打包进安装包的 Router 全被当成「别人的进程」**——
/// 应用起来后网关永远是「端口 8787 上的服务不是 Tomato Router」，聊天直接不可用。
/// Router 侧自己也同时接受这两个名字，判据保持一致。
const SERVICE_NAMES: [&str; 2] = ["tomato-router", "tomato_router"];

/// 解析 `/healthz`。`service` 不在 `SERVICE_NAMES` 里就返回 `None`——
/// 这一条是「端口上是不是 Router」的唯一判据，不能放宽成「有 status 就算」。
pub(crate) fn read_health(body: &Value) -> Option<Health> {
    let service = body.get("service").and_then(Value::as_str);
    if !service.is_some_and(|name| SERVICE_NAMES.contains(&name)) {
        return None;
    }
    Some(Health {
        version: body
            .get("version")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        instance_id: body
            .get("instance_id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        pid: body.get("pid").and_then(Value::as_u64),
        has_chat: body
            .get("features")
            .and_then(Value::as_array)
            .is_some_and(|features| features.iter().any(|item| item.as_str() == Some("chat"))),
    })
}

/// 解析 `/v1/models`。形状固定为 `{object:"list", data:[{id}]}`；
/// 缺字段的条目直接跳过，不因为一条脏数据丢掉整个列表。
pub(crate) fn read_models(body: &Value) -> Vec<String> {
    body.get("data")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("id").and_then(Value::as_str))
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// 连不上时怎么判：**被拒绝 = 没人监听**（与耗时无关）；超时才是「有人但不说话」。
///
/// 抽成纯函数是为了能测：`reqwest::Error` 造不出来，而这两种情况的界面动作
/// 完全不同——「去启动网关」和「去看是谁占了端口」不能混成一句「不可用」。
pub(crate) fn classify_connect_failure(
    refused: bool,
    is_timeout: bool,
) -> (RouterMode, &'static str) {
    if refused || !is_timeout {
        (RouterMode::Absent, "没有服务在监听")
    } else {
        (RouterMode::Foreign, "端口有进程但不响应 /healthz")
    }
}

/// 错误链里有没有 `ConnectionRefused`。
///
/// reqwest 把 io 错误包了两三层（hyper → connect error → io），只看最外层拿不到
/// kind。被拒绝是「端口没人监听」的确定信号，比耗时可靠——本机上它要两秒才回来。
fn refused_in_chain(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut current = Some(error);
    while let Some(item) = current {
        if let Some(io) = item.downcast_ref::<std::io::Error>() {
            return io.kind() == std::io::ErrorKind::ConnectionRefused;
        }
        current = item.source();
    }
    false
}

/// 探测某个端口上的网关。任何网络错误都被收敛成 `RouterStatus`，不往上抛——
/// 调用方（启动探测、状态页刷新）永远需要一句能显示的话，而不是 `Result`。
///
/// **超时不是结论**：本机实测「连没人监听的端口」要 2.05 秒才回 RST（监听中的端口
/// 只要 2ms），500ms 预算必然先到期。直接按超时判 `Foreign`，就会把「没人监听」说成
/// 「有进程但不响应」，启动时还会因此退到随机端口——8787 上于是永远起不来网关。
/// 所以超时后用更长的预算再探一次，按真实结果分类。
pub async fn probe(port: u16, token: Option<&str>) -> RouterStatus {
    let (fast, timed_out) = probe_once(port, token, PROBE_TIMEOUT).await;
    if !timed_out {
        return fast;
    }
    probe_once(port, token, SLOW_PROBE_TIMEOUT).await.0
}

/// 一次探测。第二个返回值表示「是否超时」：超时只说明预算内没有结论，不是判定。
async fn probe_once(port: u16, token: Option<&str>, budget: Duration) -> (RouterStatus, bool) {
    // `no_proxy()` 是必须的：reqwest 默认读 `HTTP_PROXY`，企业代理环境（或本机的
    // 抓包/加速工具）会把发往 127.0.0.1 的请求也丢给代理，结果是「网关明明活着，
    // 探测却超时」。本机回环永远不该走代理。
    let client = match reqwest::Client::builder()
        .timeout(budget)
        .no_proxy()
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            return (
                RouterStatus::new(RouterMode::Absent, port)
                    .with_detail(format!("无法创建探测客户端：{error}")),
                false,
            );
        }
    };
    let base = format!("http://127.0.0.1:{port}");

    let health = match client.get(format!("{base}/healthz")).send().await {
        Ok(response) if response.status().is_success() => match response.json::<Value>().await {
            Ok(body) => body,
            Err(error) => {
                return (
                    RouterStatus::new(RouterMode::Foreign, port).with_detail(format!(
                        "端口 {port} 有服务，但 /healthz 不是合法 JSON：{error}"
                    )),
                    false,
                );
            }
        },
        Ok(response) => {
            return (
                RouterStatus::new(RouterMode::Foreign, port).with_detail(format!(
                    "端口 {port} 有服务，但 /healthz 返回 {}",
                    response.status()
                )),
                false,
            );
        }
        Err(error) => {
            let timed_out = error.is_timeout();
            let (mode, detail) = classify_connect_failure(refused_in_chain(&error), timed_out);
            return (
                RouterStatus::new(mode, port).with_detail(format!("端口 {port} {detail}")),
                timed_out,
            );
        }
    };

    let Some(health) = read_health(&health) else {
        return (
            RouterStatus::new(RouterMode::Foreign, port)
                .with_detail(format!("端口 {port} 上的服务不是 Tomato Router")),
            false,
        );
    };

    let mut status = RouterStatus::new(RouterMode::Ready, port);
    status.version = health.version;
    status.instance_id = health.instance_id;
    status.pid = health.pid;

    if !health.has_chat {
        status.mode = RouterMode::TooOld;
        status.detail = Some(
            "网关版本过老：/healthz 的 features 不含 chat，只有 /v1/responses 可用。请升级 Tomato Router"
                .into(),
        );
        return (status, false);
    }

    let mut request = client.get(format!("{base}/v1/models"));
    if let Some(token) = token.filter(|value| !value.trim().is_empty()) {
        request = request.bearer_auth(token);
    }
    match request.send().await {
        Ok(response) if response.status().is_success() => match response.json::<Value>().await {
            Ok(body) => status.models = read_models(&body),
            Err(error) => {
                status.detail = Some(format!("/v1/models 返回的不是合法 JSON：{error}"));
            }
        },
        Ok(response)
            if response.status() == reqwest::StatusCode::UNAUTHORIZED
                || response.status() == reqwest::StatusCode::FORBIDDEN =>
        {
            // 这是规范没覆盖的一种情况：/healthz 永远开放，所以网关看起来是好的，
            // 但开了 require_auth 的实例会在这里 401。让用户填本地令牌，而不是
            // 报「网关未启动」。
            status.mode = RouterMode::TokenRequired;
            status.detail = Some(format!(
                "该网关实例要求本地令牌（HTTP {}），请在设置里填写",
                response.status().as_u16()
            ));
        }
        Ok(response) => {
            status.detail = Some(format!("/v1/models 返回 {}", response.status()));
        }
        Err(error) => {
            status.detail = Some(format!("拉取模型列表失败：{error}"));
        }
    }

    (status, false)
}

/// 让运行中的实例重新读配置。
///
/// 只有保存闸在落盘成功之后才调它：配置没变就不需要打扰网关。失败不重试——
/// 用户下次点「启动网关」时还会读到同一份文件，重试只是把同一件事再做一遍。
pub async fn admin_reload(port: u16, token: Option<&str>) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .no_proxy()
        .build()
        .map_err(|error| format!("无法创建请求客户端：{error}"))?;
    let mut request = client.post(format!("http://127.0.0.1:{port}/admin/reload"));
    if let Some(token) = token.filter(|value| !value.trim().is_empty()) {
        request = request.bearer_auth(token);
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("请求 /admin/reload 失败：{error}"))?;
    if response.status().is_success() {
        return Ok(());
    }
    let status = response.status();
    // Router 把真正的拒绝理由写在 `error.message` 里，比如
    // `provider \`probe\`: TOMATO_UPSTREAM_PROBE is missing`。只报状态码会让
    // 「密钥没注入」看起来像「服务器抽风」，排查方向直接跑偏。
    let body = response.text().await.unwrap_or_default();
    Err(match reload_detail(&body) {
        Some(detail) => format!("/admin/reload 返回 {status}：{detail}"),
        None => format!("/admin/reload 返回 {status}"),
    })
}

fn reload_detail(body: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    let message = parsed.get("error")?.get("message")?.as_str()?.trim();
    if message.is_empty() {
        None
    } else {
        Some(message.to_owned())
    }
}

/// `/admin/status` 里 Desk 会展示的部分。
///
/// 只取「是不是健康」用得上的字段：`auth.detail` 可能带密钥变量的说明，
/// `base_url` 属于用户配置，都不往界面搬。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderHealth {
    pub id: String,
    pub wire_api: String,
    /// `closed` / `open` / `half_open`
    pub breaker: String,
    pub inflight: u64,
    pub queue_depth: u64,
    pub last_error: Option<String>,
}

/// 读 `/admin/status`。附着模式下这是 Desk 唯一能看到「上游现在什么状态」的窗口。
///
/// 失败一律返回空列表：状态页缺一块，比让整个探测失败好。
pub async fn read_providers(port: u16, token: Option<&str>) -> Vec<ProviderHealth> {
    let Ok(client) = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .no_proxy()
        .build()
    else {
        return Vec::new();
    };
    let mut request = client.get(format!("http://127.0.0.1:{port}/admin/status"));
    if let Some(token) = token.filter(|value| !value.trim().is_empty()) {
        request = request.bearer_auth(token);
    }
    let Ok(response) = request.send().await else {
        return Vec::new();
    };
    let Ok(body) = response.json::<Value>().await else {
        return Vec::new();
    };
    body.get("providers")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    Some(ProviderHealth {
                        id: item.get("id")?.as_str()?.to_owned(),
                        wire_api: item
                            .get("wire_api")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_owned(),
                        breaker: item
                            .get("breaker")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_owned(),
                        inflight: item.get("inflight").and_then(Value::as_u64).unwrap_or(0),
                        queue_depth: item.get("queue_depth").and_then(Value::as_u64).unwrap_or(0),
                        last_error: item
                            .get("last_error")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 真机样例（Router 0.2.0 打包产物，2026-12-08 取自安装目录实测），
    /// 字段顺序按字母序——解析不得依赖顺序。
    const REAL_HEALTH: &str = r#"{"features":["responses","chat"],"instance_id":"430b0d4e-a544-407b-bdaf-b98d87834fb1","pid":42116,"providers":1,"requests_total":0,"service":"tomato_router","status":"ok","uptime_seconds":20,"version":"0.2.0"}"#;

    fn parse(text: &str) -> Value {
        serde_json::from_str(text).expect("样例 JSON")
    }

    #[test]
    fn real_healthz_is_recognised() {
        let health = read_health(&parse(REAL_HEALTH)).expect("是 Router");
        assert_eq!(health.version.as_deref(), Some("0.2.0"));
        assert_eq!(health.pid, Some(42116));
        assert_eq!(
            health.instance_id.as_deref(),
            Some("430b0d4e-a544-407b-bdaf-b98d87834fb1")
        );
        assert!(health.has_chat);
    }

    /// Router 0.2.0 之前 `/healthz` 的 `service` 是连字符写法，附着的旧实例还要能认。
    #[test]
    fn legacy_service_name_is_still_a_router() {
        let body = json!({"service": "tomato-router", "features": ["responses", "chat"]});
        let health = read_health(&body).expect("旧版本也要认");
        assert!(health.has_chat);
    }

    #[test]
    fn other_service_is_not_a_router() {
        let body = json!({"status": "ok", "service": "something-else", "version": "1.0.0"});
        assert!(read_health(&body).is_none());
    }

    #[test]
    fn missing_service_is_not_a_router() {
        // 一个恰好也有 /healthz 的服务不能被误判成 Router。
        let body = json!({"status": "ok"});
        assert!(read_health(&body).is_none());
    }

    #[test]
    fn old_gateway_without_chat_is_flagged() {
        let body =
            json!({"service": "tomato-router", "features": ["responses"], "version": "0.1.0"});
        let health = read_health(&body).expect("是 Router");
        assert!(!health.has_chat);
    }

    #[test]
    fn missing_features_counts_as_too_old() {
        let body = json!({"service": "tomato-router", "version": "0.1.0"});
        let health = read_health(&body).expect("是 Router");
        assert!(!health.has_chat);
    }

    #[test]
    fn models_are_read_in_order() {
        let body = json!({"object": "list", "data": [
            {"created": 1, "id": "gpt-6-luna", "object": "model"},
            {"created": 1, "id": "claude-opus-5-5", "object": "model"}
        ]});
        assert_eq!(read_models(&body), vec!["gpt-6-luna", "claude-opus-5-5"]);
    }

    #[test]
    fn malformed_model_entries_are_skipped() {
        let body = json!({"data": [{"id": "ok"}, {"object": "model"}, {"id": 42}]});
        assert_eq!(read_models(&body), vec!["ok"]);
    }

    #[test]
    fn missing_models_field_is_empty() {
        assert!(read_models(&json!({"object": "list"})).is_empty());
    }

    /// 真实案例：换了上游、第一次填密钥后保存，`/admin/reload` 返回 400，
    /// 真实原因是 `TOMATO_UPSTREAM_PROBE is missing`。只报「返回 400」时
    /// 用户只能猜，而这条原文直接指向「变量没注入，要重启进程」。
    #[test]
    fn reload_detail_reads_the_gateway_error_message() {
        let body = r#"{"error":{"code":"invalid_request","message":"provider `probe`: TOMATO_UPSTREAM_PROBE is missing","type":"gateway_error"}}"#;
        assert_eq!(
            reload_detail(body),
            Some("provider `probe`: TOMATO_UPSTREAM_PROBE is missing".to_owned())
        );
    }

    #[test]
    fn reload_detail_tolerates_non_json_bodies() {
        assert_eq!(reload_detail("<html>400</html>"), None);
        assert_eq!(reload_detail(r#"{"error":{"message":"  "}}"#), None);
    }

    /// 「没人监听」与「有人但不说话」必须是两种结论：前者让用户去启动网关，
    /// 后者让用户去查端口被谁占了。合并成一句「不可用」等于让用户自己猜。
    #[test]
    fn connect_failures_are_classified_by_reason() {
        let (mode, _) = classify_connect_failure(false, false);
        assert_eq!(mode, RouterMode::Absent);
        let (mode, _) = classify_connect_failure(false, true);
        assert_eq!(mode, RouterMode::Foreign);
    }

    /// 被拒绝就是「没人监听」，跟它多晚才回来无关。
    ///
    /// 本机连空端口要 2.05 秒才回 RST，500ms 预算必然先到期；按超时判 `Foreign`
    /// 会让启动时的网关永远退到随机端口（8787 上起不来），状态页还会说反话。
    #[test]
    fn refused_is_absent_even_when_it_arrives_late() {
        let (mode, detail) = classify_connect_failure(true, false);
        assert_eq!(mode, RouterMode::Absent);
        assert!(detail.contains("没有服务"), "{detail}");
        // 拒绝与超时同时成立（先超时、随后拿到拒绝）也按拒绝算。
        let (mode, _) = classify_connect_failure(true, true);
        assert_eq!(mode, RouterMode::Absent);
    }

    #[test]
    fn refused_is_found_through_the_wrapper_chain() {
        #[derive(Debug)]
        struct Wrapped(std::io::Error);
        impl std::fmt::Display for Wrapped {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(formatter, "connect failed")
            }
        }
        impl std::error::Error for Wrapped {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(&self.0)
            }
        }

        let refused = Wrapped(std::io::Error::from(std::io::ErrorKind::ConnectionRefused));
        assert!(refused_in_chain(&refused));
        let timed_out = Wrapped(std::io::Error::from(std::io::ErrorKind::TimedOut));
        assert!(!refused_in_chain(&timed_out));
    }
}
