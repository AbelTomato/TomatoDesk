//! 一轮失败的归类：把 harness 的原话翻译成「用户能据此做什么」。
//!
//! TomatoAgent 把失败都塞进 JSON-RPC error（居多 `-32603`）或退出码里，原文对用户
//! 没有信息量：`model request failed（-32603）` 既不说清是密钥错了还是上游不通，
//! 也不提它自己写在 stderr 的 `missing config:`。这里统一按「错误原文 + harness 的
//! stderr 尾部」判定成一组稳定 code，前端据此选文案，消息里带上能行动的细节。
//!
//! 只做分类、不改错误本身：判定不中时原样透出 `AcpError` 的 code 与文案，
//! 宁可少分类，也不要把「渠道鉴权失败」这种结论硬套到别的问题上。

use crate::infrastructure::agent::acp::AcpError;

/// 一条失败的可展示形态。`code` 落库给前端选文案，`message` 直接进错误横幅。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

/// 从 `missing config: TOMATODESK_LLM_MODEL` 里取出变量名。
const MISSING_CONFIG: &str = "missing config:";

pub fn classify(error: &AcpError, stderr_tail: &[String]) -> Failure {
    // 两份文本：小写的用于匹配，原文的用于取变量名（`TOMATODESK_LLM_MODEL` 不能被折成小写）。
    let raw = raw_text(error, stderr_tail);
    let haystack = raw.to_lowercase();

    if let Some(variable) = missing_config(&raw) {
        return Failure {
            code: "harness_config_missing",
            message: format!("harness 配置缺失：{variable}（检查该 harness 的启动环境变量）"),
        };
    }

    // `-32602` 是「你发的东西不合契约」，不是上游的问题：要么 Desk 的参数形状变了，
    // 要么 harness 换了 schema。混进「数据面/鉴权」会让排查方向完全跑偏。
    if mentions_invalid_params(&haystack) {
        return Failure {
            code: "request_rejected",
            message: format!("harness 拒绝了这次请求：{error}"),
        };
    }

    // harness 自己判定的业务 code 最可信：`llm_http_502` 明确指向上游，不该被
    // stderr 里任何一行「mcp ... fail」的残留日志抢走结论。
    if let Some(code) = harness_code(error)
        && let Some(failure) = from_harness_code(&code)
    {
        return failure;
    }

    if mentions_auth(&haystack) {
        return Failure {
            code: "llm_auth_failed",
            message: "渠道鉴权失败：检查网关上游的密钥与额度".to_owned(),
        };
    }

    // 超时要先判：stderr 里残留的 MCP 日志会把 `session/new` 的挂起误判成「数据面启动失败」，
    // 而真相是「对端根本没在预算内回话」——两者的下一步动作完全不同。
    if let AcpError::Timeout(stage) = error {
        return Failure {
            code: "timeout",
            message: match last_line(stderr_tail) {
                Some(line) => {
                    format!("等待 {stage} 超时，harness 未在预算内回话（最后一行：{line}）")
                }
                None => format!("等待 {stage} 超时，harness 未在预算内回话"),
            },
        };
    }

    // 数据面起不来时 harness 通常先报 MCP 相关失败，再以 `-32603` 收场。原文要留着：
    // 它的 `data.code`（`mcp_startup_failed` / `unsupported_mcp_transport`）是唯一线索。
    if mentions_mcp_startup(stderr_tail) {
        return Failure {
            code: "mcp_startup_failed",
            message: match last_line(stderr_tail) {
                Some(line) => format!("数据面启动失败：{error}（harness：{line}）"),
                None => format!("数据面启动失败：{error}"),
            },
        };
    }

    if upstream_request_failed(error, &haystack) {
        return Failure {
            code: "llm_unreachable",
            message: match last_line(stderr_tail) {
                Some(line) => format!("渠道请求失败（上游不可达或鉴权失败）：{line}"),
                None => "渠道请求失败（上游不可达或鉴权失败）".to_owned(),
            },
        };
    }

    Failure {
        code: error.code(),
        message: error.to_string(),
    }
}

fn raw_text(error: &AcpError, stderr_tail: &[String]) -> String {
    let mut text = error.to_string();
    for line in stderr_tail {
        text.push('\n');
        text.push_str(line);
    }
    text
}

fn missing_config(haystack: &str) -> Option<String> {
    let start = haystack.find(MISSING_CONFIG)? + MISSING_CONFIG.len();
    let rest = haystack[start..].trim_start();
    let variable = rest
        .split(|character: char| {
            character.is_whitespace() || matches!(character, '，' | ',' | '。' | '.' | ')' | '）')
        })
        .next()
        .unwrap_or_default()
        .trim();
    if variable.is_empty() {
        None
    } else {
        Some(variable.to_owned())
    }
}

fn mentions_invalid_params(haystack: &str) -> bool {
    haystack.contains("-32602") || haystack.contains("invalid params")
}

fn mentions_auth(haystack: &str) -> bool {
    const MARKERS: [&str; 4] = ["401", "unauthorized", "invalid api key", "invalid_api_key"];
    MARKERS.iter().any(|marker| haystack.contains(marker))
}

/// harness 写在错误/`data.code` 里的业务 code，比如 `llm_http_502`。
///
/// 只看 `AcpError` 自己的文本：stderr 里混着正常的启动日志（`mcp_servers=1`），
/// 把它一起扫会让「上游 502」被读成「数据面起不来」。
fn harness_code(error: &AcpError) -> Option<String> {
    error
        .to_string()
        .split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .find(|token| {
            token.starts_with("llm_")
                || matches!(*token, "mcp_startup_failed" | "unsupported_mcp_transport")
        })
        .map(str::to_owned)
}

fn from_harness_code(code: &str) -> Option<Failure> {
    if let Some(status) = code.strip_prefix("llm_http_") {
        return Some(match status {
            "401" | "403" => Failure {
                code: "llm_auth_failed",
                message: format!("渠道鉴权失败：上游返回 HTTP {status}，检查网关上游的密钥与额度"),
            },
            "429" => Failure {
                code: "llm_rate_limited",
                message: format!("渠道限流：上游返回 HTTP {status}，稍后重试或换一个 provider"),
            },
            _ => Failure {
                code: "llm_unreachable",
                message: format!(
                    "渠道请求失败：上游返回 HTTP {status}（网关 {code}），\
                     检查设置里的上游地址与密钥——部分中转把鉴权失败包成 5xx"
                ),
            },
        });
    }

    match code {
        "mcp_startup_failed" => Some(Failure {
            code: "mcp_startup_failed",
            message: "数据面启动失败：`tomatodesk --mcp-stdio` 未能启动\
                      （网关 mcp_startup_failed，检查数据库是否可读）"
                .to_owned(),
        }),
        "unsupported_mcp_transport" => Some(Failure {
            code: "mcp_startup_failed",
            message: "数据面启动失败：harness 不支持这个 MCP 传输方式\
                      （网关 unsupported_mcp_transport，需要走 stdio）"
                .to_owned(),
        }),
        _ => None,
    }
}

/// 只在**同一行**里同时出现 mcp 与启动失败短语才算数。跨行拼 haystack 会把
/// 「上一行的 mcp 日志 + 这一行的 prompt failed」凑成一次不存在的失败。
fn mentions_mcp_startup(stderr_tail: &[String]) -> bool {
    const FAILURES: [&str; 5] = [
        "mcp startup failed",
        "failed to start mcp",
        "mcp server failed",
        "could not start mcp",
        "mcp connect failed",
    ];
    stderr_tail.iter().any(|line| {
        let line = line.to_lowercase();
        FAILURES.iter().any(|marker| line.contains(marker))
    })
}

/// JSON-RPC 内部错误（`-32603`）在实际链路里几乎都是「模型请求没打通」。
fn upstream_request_failed(error: &AcpError, haystack: &str) -> bool {
    let internal_error = matches!(error, AcpError::Protocol(_)) && haystack.contains("-32603");
    internal_error || haystack.contains("model request failed")
}

fn last_line(stderr_tail: &[String]) -> Option<String> {
    stderr_tail
        .iter()
        .rev()
        .map(|line| line.trim())
        .find(|line| !line.is_empty())
        .map(|line| line.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn missing_config_names_the_variable() {
        let error = AcpError::Exited(Some(2));
        let failure = classify(
            &error,
            &lines(&["error: missing config: TOMATODESK_LLM_MODEL"]),
        );
        assert_eq!(failure.code, "harness_config_missing");
        assert!(
            failure.message.contains("TOMATODESK_LLM_MODEL"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn invalid_params_is_a_contract_problem_not_an_upstream_one() {
        // 真实案例：`mcpServers[].env` 写成对象，被对端 schema 判成「不是 stdio server」。
        let error = AcpError::Protocol(
            "session/new: Invalid params（-32602）：mcpServers.0.HttpMcpServer.url — Field required"
                .into(),
        );
        let failure = classify(&error, &lines(&["uvicorn running"]));
        assert_eq!(failure.code, "request_rejected");
        assert!(
            failure.message.contains("mcpServers.0"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn timeout_is_not_masked_by_stale_mcp_log_lines() {
        // 真实案例：`session/new` 挂到 30 秒超时，stderr 里还留着 MCP 相关日志，
        // 结果被报成「数据面启动失败」，排查方向直接跑偏。
        let error = AcpError::Timeout("session/new");
        let failure = classify(
            &error,
            &lines(&["INFO app.acp.server: session mcp startup failed code=unknown"]),
        );
        assert_eq!(failure.code, "timeout");
        assert!(
            failure.message.contains("session/new"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn mcp_startup_failure_keeps_the_rpc_detail() {
        let error = AcpError::Protocol(
            "session/new: MCP server failed to start（-32603）：mcp_startup_failed".into(),
        );
        let failure = classify(&error, &[]);
        assert_eq!(failure.code, "mcp_startup_failed");
        assert!(
            failure.message.contains("mcp_startup_failed"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn upstream_http_status_wins_over_stale_mcp_log_lines() {
        // 真实案例：会话建好了，`session/prompt` 返回 `llm_http_502`（上游不通），
        // stderr 里留着正常的 `mcp_servers=1` 与 `prompt failed`，跨行拼接后
        // 被读成「数据面启动失败」——把用户送去查数据库，方向完全错。
        let error = AcpError::Protocol(
            "session/prompt: model request failed（-32603）：llm_http_502".into(),
        );
        let failure = classify(
            &error,
            &lines(&[
                "INFO app.harness.mcp: mcp_servers=1 tools=10",
                "WARNING app.acp.server: prompt failed code=llm_http_502",
            ]),
        );
        assert_eq!(failure.code, "llm_unreachable");
        assert!(failure.message.contains("502"), "{}", failure.message);
        assert!(!failure.message.contains("数据面"), "{}", failure.message);
    }

    #[test]
    fn upstream_429_is_rate_limited() {
        let error = AcpError::Protocol(
            "session/prompt: model request failed（-32603）：llm_http_429".into(),
        );
        let failure = classify(&error, &[]);
        assert_eq!(failure.code, "llm_rate_limited");
        assert!(failure.message.contains("429"), "{}", failure.message);
    }

    #[test]
    fn upstream_401_from_harness_code_is_auth_failure() {
        let error = AcpError::Protocol(
            "session/prompt: model request failed（-32603）：llm_http_401".into(),
        );
        let failure = classify(&error, &[]);
        assert_eq!(failure.code, "llm_auth_failed");
    }

    #[test]
    fn unauthorized_upstream_is_auth_failure() {
        let error = AcpError::Protocol("model request failed（-32603）".into());
        let failure = classify(&error, &lines(&["upstream returned 401 Unauthorized"]));
        assert_eq!(failure.code, "llm_auth_failed");
    }

    #[test]
    fn mcp_startup_failure_points_at_the_data_plane() {
        let error = AcpError::Protocol("model request failed（-32603）".into());
        let failure = classify(&error, &lines(&["mcp server failed to start: db locked"]));
        assert_eq!(failure.code, "mcp_startup_failed");
    }

    #[test]
    fn other_internal_errors_keep_the_last_stderr_line() {
        let error = AcpError::Protocol("model request failed（-32603）".into());
        let failure = classify(
            &error,
            &lines(&["trying upstream 127.0.0.1:9", "connection refused", ""]),
        );
        assert_eq!(failure.code, "llm_unreachable");
        assert!(
            failure.message.contains("connection refused"),
            "{}",
            failure.message
        );
        assert!(
            !failure.message.contains("trying upstream"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn internal_error_without_stderr_still_reads_as_upstream() {
        let error = AcpError::Protocol("model request failed（-32603）".into());
        let failure = classify(&error, &[]);
        assert_eq!(failure.code, "llm_unreachable");
        assert_eq!(failure.message, "渠道请求失败（上游不可达或鉴权失败）");
    }

    #[test]
    fn unknown_failures_keep_their_own_code() {
        let error = AcpError::Spawn("找不到可执行文件".into());
        let failure = classify(&error, &[]);
        assert_eq!(failure.code, "spawn_failed");
        assert!(failure.message.contains("找不到可执行文件"));
    }
}
