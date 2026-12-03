//! Codex 的启动投影。
//!
//! 与 TomatoAgent 的差别决定它不能复用同一份实现：
//!
//! - 走 `codex-acp` 适配器，通常是 `npx @zed-industries/codex-acp` 拉起来的，
//!   命令解析必须支持 `.cmd`（Windows 上只有 `npx.cmd`）。
//! - 网关地址与密钥写进它自己的 `config.toml`（`CODEX_HOME` 指向按会话隔离的目录），
//!   不能碰用户 `~/.codex`——Codex Desktop 正在用那份配置。
//!
//! 为什么必须按会话隔离：`config.toml` 里的 `model` 是顶层字段，进程启动时读一次。
//! 所有会话共用一份文件时，后启动的会话会改掉前面的文件；进程重启后就会用上
//! 别人的模型。目录按会话切开，这个问题不存在。
//!
//! 密钥写法与 TomatoAgent 统一：`TOMATODESK_LLM_KEY` 的值是 Router 的本地令牌
//! （`require_auth` 关闭时是占位值），不是任何上游密钥。

use std::path::{Path, PathBuf};

use crate::{domain::agent::Provider, infrastructure::agent::endpoint::GatewayEndpoint};

use super::{ConfigFile, DriverError, LaunchContext, set_env};

/// `codex-acp` 的默认拉起参数。描述符留空时用它；写了别的就原样用。
const DEFAULT_ARGS: [&str; 2] = ["-y", "@zed-industries/codex-acp"];

/// Codex 认的环境变量：配置目录 + 网关令牌。
const CODEX_HOME: &str = "CODEX_HOME";
const API_KEY: &str = "TOMATODESK_LLM_KEY";

/// 生成的 provider 名，与 `config.toml` 里 `model_provider` 的值必须一致。
const PROVIDER_NAME: &str = "tomatodesk";

pub fn plan(
    provider: &Provider,
    model: Option<&str>,
    gateway: Option<&GatewayEndpoint>,
    session_dir: Option<&Path>,
) -> Result<LaunchContext, DriverError> {
    let gateway = gateway.ok_or_else(|| {
        DriverError::GatewayNotReady("尚未初始化网关运行时，无法写入 Codex 配置".into())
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

    // 会话目录由调用方给（`agent-sandbox/<provider>/<conversation>`）；
    // 探测阶段没有会话，调用方给 `probe`。都缺时退回描述符的沙箱目录，
    // 至少不会把配置写到用户 `~/.codex`。
    let root = session_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(provider.cwd.trim()));
    let codex_home = root.join("codex-home");
    let work = root.join("work");

    let mut env = provider
        .env
        .iter()
        .map(|item| (item.name.clone(), item.value.clone()))
        .collect::<Vec<_>>();
    set_env(&mut env, CODEX_HOME, codex_home.to_string_lossy());
    set_env(&mut env, API_KEY, gateway.api_key());

    Ok(LaunchContext {
        command: provider.command.trim().to_owned(),
        args: args_of(provider),
        cwd: work,
        env,
        files: vec![ConfigFile {
            path: codex_home.join("config.toml"),
            contents: config_toml(model, &gateway.base_url()),
        }],
    })
}

fn args_of(provider: &Provider) -> Vec<String> {
    if provider.args.is_empty() {
        DEFAULT_ARGS.iter().map(|arg| (*arg).to_owned()).collect()
    } else {
        provider.args.clone()
    }
}

/// 规范 §4.4 的字段，一个都不能少：
///
/// - `model` / `model_provider`：不指到本地网关，Codex 会去打官方 API。
/// - `approval_policy="never"` + `sandbox_mode="read-only"`：Desk 不给写权限，
///   与其让用户在弹窗里点拒绝，不如让它在策略层就做不到。
/// - `web_search="disabled"`：只读不等于允许出网检索。
/// - `requires_openai_auth=false`：否则 Codex 会去找 OpenAI 的登录态。
fn config_toml(model: &str, base_url: &str) -> String {
    format!(
        r#"model = {model}
model_provider = "{PROVIDER_NAME}"
approval_policy = "never"
sandbox_mode = "read-only"
web_search = "disabled"

[model_providers.{PROVIDER_NAME}]
name = "TomatoRouter"
base_url = {base_url}
wire_api = "responses"
env_key = "{API_KEY}"
requires_openai_auth = false
"#,
        model = toml_string(model),
        base_url = toml_string(base_url),
    )
}

/// TOML 基本字符串转义。模型名与地址都可能来自用户输入，直接插进模板会写出坏文件。
fn toml_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for character in value.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            other => escaped.push(other),
        }
    }
    escaped.push('"');
    escaped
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
    fn assembles_home_key_and_config_file() {
        let provider = provider(HarnessKind::Codex);
        let dir = Path::new("C:/sandbox/codex/conv-1");
        let context = plan(
            &provider,
            Some("gpt-6-luna"),
            Some(&gateway(true, &[])),
            Some(dir),
        )
        .expect("能组装");

        assert_eq!(
            context.args,
            vec!["-y".to_owned(), "@zed-industries/codex-acp".to_owned()]
        );
        assert_eq!(context.cwd, dir.join("work"));
        assert_eq!(
            env_of(&context, CODEX_HOME),
            Some(dir.join("codex-home").to_string_lossy().as_ref())
        );
        assert_eq!(env_of(&context, API_KEY), Some("tomatodesk-local"));
        // 描述符里的非密变量要保留。
        assert_eq!(env_of(&context, "TOMATODESK_LOG_LEVEL"), Some("info"));

        let file = context.files.first().expect("要生成 config.toml");
        assert_eq!(file.path, dir.join("codex-home").join("config.toml"));
        assert!(file.contents.contains("model = \"gpt-6-luna\""));
        assert!(file.contents.contains("model_provider = \"tomatodesk\""));
        assert!(file.contents.contains("wire_api = \"responses\""));
        assert!(
            file.contents
                .contains("base_url = \"http://127.0.0.1:18787/v1\"")
        );
        assert!(file.contents.contains("requires_openai_auth = false"));
        assert!(file.contents.contains("sandbox_mode = \"read-only\""));
    }

    /// 会话没选模型时用网关列出的第一个，与 TomatoAgent 的回退顺序一致。
    #[test]
    fn falls_back_to_the_first_gateway_model() {
        let provider = provider(HarnessKind::Codex);
        let context = plan(
            &provider,
            None,
            Some(&gateway(true, &["m1", "m2"])),
            Some(Path::new("C:/sandbox/c")),
        )
        .expect("能组装");
        assert!(context.files[0].contents.contains("model = \"m1\""));
    }

    #[test]
    fn missing_model_and_empty_list_is_a_config_error() {
        let provider = provider(HarnessKind::Codex);
        let error = plan(
            &provider,
            Some("  "),
            Some(&gateway(true, &[])),
            Some(Path::new("C:/sandbox/c")),
        )
        .unwrap_err();
        assert_eq!(error.code(), "missing_config");
    }

    /// 网关没就绪时必须在 spawn 前失败：配置写出去也只会指向一个没人监听的端口。
    #[test]
    fn not_ready_gateway_is_reported_before_spawn() {
        let provider = provider(HarnessKind::Codex);
        let error = plan(
            &provider,
            Some("m1"),
            Some(&gateway(false, &[])),
            Some(Path::new("C:/sandbox/c")),
        )
        .unwrap_err();
        assert_eq!(error.code(), "gateway_not_ready");
    }

    /// 描述符写了参数就原样用，不再补默认值——写错的子命令不该被悄悄纠正。
    #[test]
    fn descriptor_args_win_over_defaults() {
        let mut provider = provider(HarnessKind::Codex);
        provider.args = vec!["@zed-industries/codex-acp@1.2.3".into()];
        let context = plan(
            &provider,
            Some("m1"),
            Some(&gateway(true, &[])),
            Some(Path::new("C:/sandbox/c")),
        )
        .expect("能组装");
        assert_eq!(
            context.args,
            vec!["@zed-industries/codex-acp@1.2.3".to_owned()]
        );
    }

    /// 没有会话目录时退回描述符沙箱：可以跑，但绝不落到 `~/.codex`。
    #[test]
    fn without_session_dir_falls_back_to_the_sandbox() {
        let provider = provider(HarnessKind::Codex);
        let context = plan(&provider, Some("m1"), Some(&gateway(true, &[])), None).expect("能组装");
        assert_eq!(context.cwd, Path::new("C:/sandbox/work"));
        assert!(env_of(&context, CODEX_HOME).is_some_and(|value| value.starts_with("C:/sandbox")));
    }

    /// 模型名带引号时不能写出坏 TOML：转义必须在模板层做。
    #[test]
    fn model_names_are_escaped() {
        let provider = provider(HarnessKind::Codex);
        let context = plan(
            &provider,
            Some("weird\"model\\name"),
            Some(&gateway(true, &[])),
            Some(Path::new("C:/sandbox/c")),
        )
        .expect("能组装");
        let contents = &context.files[0].contents;
        assert!(
            contents.contains(r#"model = "weird\"model\\name""#),
            "{contents}"
        );
    }
}
