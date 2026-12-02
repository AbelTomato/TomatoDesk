//! 网关入口快照：驱动层组装 `TOMATODESK_LLM_*` 时唯一需要的几个值。
//!
//! 为什么单独建模而不是直接传 `GatewayRuntime`：驱动层在 `infrastructure`，
//! 网关运行时在 `application`，反向依赖会把两层粘死。这里只保留「端口、是否就绪、
//! 本地令牌、模型列表」四样，探测与会话各自取一份，互不共享可变状态。

/// 没有本地令牌时填的占位值。`require_auth` 关闭的 Router 不校验它；
/// 开了的话本来就需要用户去设置页填令牌，这里编一个真密钥反而更糟。
pub const LOCAL_PLACEHOLDER_KEY: &str = "tomatodesk-local";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GatewayEndpoint {
    /// **当前**端口，不是 `preferred_port`：端口被别人占着时网关会退到随机端口。
    pub port: u16,
    pub ready: bool,
    /// 没就绪时给用户看的一句话。
    pub detail: Option<String>,
    /// 附着到开了 `require_auth` 的实例时用的本地令牌，与上游密钥无关。
    pub token: Option<String>,
    /// `/v1/models` 的结果，按 Router 返回顺序。
    pub models: Vec<String>,
}

impl GatewayEndpoint {
    /// OpenAI 兼容入口。TomatoAgent 的 `openai_compat` 客户端直接拼这个前缀。
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    pub fn api_key(&self) -> &str {
        match self.token.as_deref() {
            Some(token) if !token.trim().is_empty() => token,
            _ => LOCAL_PLACEHOLDER_KEY,
        }
    }

    /// 会话没指定模型时的回退：网关列出的第一个。
    pub fn first_model(&self) -> Option<&str> {
        self.models
            .iter()
            .map(String::as_str)
            .find(|model| !model.trim().is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(token: Option<&str>) -> GatewayEndpoint {
        GatewayEndpoint {
            port: 18787,
            ready: true,
            detail: None,
            token: token.map(str::to_owned),
            models: vec!["gpt-6-luna".into()],
        }
    }

    #[test]
    fn base_url_follows_the_actual_port() {
        assert_eq!(endpoint(None).base_url(), "http://127.0.0.1:18787/v1");
    }

    /// 缺令牌时用占位值，不能留空：空 key 在多数客户端会被判成「未配置」直接报错。
    #[test]
    fn missing_token_falls_back_to_placeholder() {
        assert_eq!(endpoint(None).api_key(), LOCAL_PLACEHOLDER_KEY);
        assert_eq!(endpoint(Some("  ")).api_key(), LOCAL_PLACEHOLDER_KEY);
        assert_eq!(endpoint(Some("local-token")).api_key(), "local-token");
    }

    #[test]
    fn first_model_skips_blanks() {
        let mut endpoint = endpoint(None);
        endpoint.models = vec![String::new(), "m1".into()];
        assert_eq!(endpoint.first_model(), Some("m1"));
    }
}
