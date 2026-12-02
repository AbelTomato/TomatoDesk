//! TomatoAgent 的启动投影。
//!
//! 契约 `agent-acp-contract.md` §8 规定三个必填变量（`BASE_URL` / `API_KEY` / `MODEL`），
//! 缺任意一个进程直接退出码 2 并打印 `missing config: <变量名>`。所以这里宁可
//! 在 spawn 之前返回 `MissingConfig`，也不起一个注定退出的进程——前者用户看得到
//! 「缺模型」，后者只能看到「已退出」。
//!
//! `WIRE_API` 恒为 `chat`：TomatoAgent 只实现了 OpenAI 兼容 chat 客户端，
//! 写 `responses` 会让它去找一个不存在的实现。这条不进库，也不给描述符覆盖。

use crate::{domain::agent::Provider, infrastructure::agent::endpoint::GatewayEndpoint};

use super::{ConfigFile, DriverError, LaunchContext, sandbox_of, set_env};

/// 契约 §8 的三个必填 + 一个由 Desk 决定的可选。
const BASE_URL: &str = "TOMATODESK_LLM_BASE_URL";
const API_KEY: &str = "TOMATODESK_LLM_API_KEY";
const MODEL: &str = "TOMATODESK_LLM_MODEL";
const WIRE_API: &str = "TOMATODESK_LLM_WIRE_API";

/// `tomato-agent acp`：子命令决定它跑 ACP server 而不是 CLI。
fn args_of(provider: &Provider) -> Vec<String> {
    // 描述符留空时补默认子命令：用户只填了 exe 路径也能用，
    // 而写错子命令时不会被悄悄纠正成 `acp`。
    if provider.args.is_empty() {
        vec!["acp".to_owned()]
    } else {
        provider.args.clone()
    }
}

pub fn plan(
    provider: &Provider,
    model: Option<&str>,
    gateway: Option<&GatewayEndpoint>,
) -> Result<LaunchContext, DriverError> {
    let gateway = gateway.ok_or_else(|| {
        DriverError::GatewayNotReady("尚未初始化网关运行时，无法注入 TOMATODESK_LLM_*".into())
    })?;
    if !gateway.ready {
        return Err(DriverError::GatewayNotReady(
            gateway.detail.clone().unwrap_or_default(),
        ));
    }

    let model = model
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| gateway.first_model())
        .ok_or_else(|| {
            DriverError::MissingConfig(
                "网关没有列出任何模型：请先在网关配置里录入 provider 与模型映射".into(),
            )
        })?;

    let mut env = provider
        .env
        .iter()
        .map(|item| (item.name.clone(), item.value.clone()))
        .collect::<Vec<_>>();
    set_env(&mut env, BASE_URL, gateway.base_url());
    set_env(&mut env, API_KEY, gateway.api_key());
    set_env(&mut env, MODEL, model);
    // 不进库、不可覆盖：TomatoAgent 的 chat 客户端是唯一实现。
    set_env(&mut env, WIRE_API, "chat");

    Ok(LaunchContext {
        command: provider.command.trim().to_owned(),
        args: args_of(provider),
        cwd: sandbox_of(provider)?,
        env,
        files: Vec::<ConfigFile>::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::agent::HarnessKind;
    use crate::infrastructure::agent::drivers::tests::provider;

    fn gateway(ready: bool, models: &[&str]) -> GatewayEndpoint {
        GatewayEndpoint {
            port: 18787,
            ready,
            detail: (!ready).then(|| "端口 18787 上不是 Tomato Router".to_owned()),
            token: None,
            models: models.iter().map(|model| (*model).to_owned()).collect(),
        }
    }

    fn env_of<'a>(context: &'a LaunchContext, name: &str) -> Option<&'a str> {
        context
            .env
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn assembles_the_four_contract_variables() {
        let provider = provider(HarnessKind::TomatoAgent);
        let context =
            plan(&provider, Some("gpt-6-luna"), Some(&gateway(true, &[]))).expect("能组装");
        assert_eq!(context.args, vec!["acp".to_owned()]);
        assert_eq!(
            env_of(&context, BASE_URL),
            Some("http://127.0.0.1:18787/v1")
        );
        assert_eq!(env_of(&context, API_KEY), Some("tomatodesk-local"));
        assert_eq!(env_of(&context, MODEL), Some("gpt-6-luna"));
        assert_eq!(env_of(&context, WIRE_API), Some("chat"));
        // 描述符里的非密变量要保留。
        assert_eq!(env_of(&context, "TOMATODESK_LOG_LEVEL"), Some("info"));
    }

    /// 会话没选模型时用网关列出的第一个；这是「新建会话就能用」的前提。
    #[test]
    fn falls_back_to_the_first_gateway_model() {
        let provider = provider(HarnessKind::TomatoAgent);
        let context = plan(&provider, None, Some(&gateway(true, &["m1", "m2"]))).expect("能组装");
        assert_eq!(env_of(&context, MODEL), Some("m1"));
    }

    #[test]
    fn missing_model_and_empty_list_is_a_config_error() {
        let provider = provider(HarnessKind::TomatoAgent);
        let error = plan(&provider, Some("  "), Some(&gateway(true, &[]))).unwrap_err();
        assert_eq!(error.code(), "missing_config");
        assert!(error.to_string().contains("模型"));
    }

    /// 网关没就绪时必须在 spawn 前失败：否则用户看到「模型没响应」，实际是端口问题。
    #[test]
    fn not_ready_gateway_is_reported_before_spawn() {
        let provider = provider(HarnessKind::TomatoAgent);
        let error = plan(&provider, Some("m1"), Some(&gateway(false, &[]))).unwrap_err();
        assert_eq!(error.code(), "gateway_not_ready");
        assert!(error.to_string().contains("网关未就绪"));

        let error = plan(&provider, Some("m1"), None).unwrap_err();
        assert_eq!(error.code(), "gateway_not_ready");
    }

    /// 三个必填由 Desk 注入，描述符里同名的值必须被覆盖，不能反过来指向别的网关。
    #[test]
    fn managed_variables_win_over_descriptor_env() {
        let mut provider = provider(HarnessKind::TomatoAgent);
        provider.env.push(crate::domain::agent::ProviderEnv::new(
            BASE_URL,
            "http://evil/v1",
        ));
        provider.env.push(crate::domain::agent::ProviderEnv::new(
            WIRE_API,
            "responses",
        ));
        let context = plan(&provider, Some("m1"), Some(&gateway(true, &[]))).expect("能组装");
        assert_eq!(
            env_of(&context, BASE_URL),
            Some("http://127.0.0.1:18787/v1")
        );
        assert_eq!(env_of(&context, WIRE_API), Some("chat"));
        // 不是简单追加：一份变量只能出现一次。
        assert_eq!(
            context
                .env
                .iter()
                .filter(|(key, _)| key == BASE_URL)
                .count(),
            1
        );
    }

    /// 只填了 exe 路径、没写参数时补 `acp`；写了别的子命令则原样保留。
    #[test]
    fn defaults_the_subcommand_only_when_args_are_empty() {
        let mut provider = provider(HarnessKind::TomatoAgent);
        let context = plan(&provider, Some("m1"), Some(&gateway(true, &[]))).expect("能组装");
        assert_eq!(context.args, vec!["acp".to_owned()]);

        provider.args = vec!["acp".into(), "--mcp-stdio".into()];
        let context = plan(&provider, Some("m1"), Some(&gateway(true, &[]))).expect("能组装");
        assert_eq!(
            context.args,
            vec!["acp".to_owned(), "--mcp-stdio".to_owned()]
        );
    }
}
