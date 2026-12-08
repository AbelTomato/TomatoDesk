use serde::{Deserialize, Serialize};

/// 对话 Agent 的总开关存在 `app_settings` 的这一个键下。
///
/// 与数据域开关（`agent.data_scopes`）分开存：那是「Agent 能看什么」，
/// 这是「Agent 这个功能在不在」，两者的默认值与回滚含义都不同。
pub const AGENT_ENABLED_KEY: &str = "agent.enabled";

/// 缺省**开启**。升级上来的库没有这一行，不能因为缺键就把功能关掉——
/// 那会让 0.9.3 的老用户升到 1.0.0 后看不到对话页，还以为装坏了。
pub fn enabled_from_setting(value: Option<&str>) -> bool {
    let Some(raw) = value.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return true;
    };
    !matches!(
        raw.to_ascii_lowercase().as_str(),
        "false" | "0" | "off" | "no"
    )
}

/// 落库的写法固定成 `true` / `false`，不写 JSON、不写多值——
/// 这个键只有一个语义，任何多余结构都只会让排查时多一次猜测。
pub fn setting_value(enabled: bool) -> &'static str {
    if enabled { "true" } else { "false" }
}

/// 设置页与对话页共用的状态。带一句现成的说明，界面不用各自拼文案。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToggle {
    pub enabled: bool,
}

impl AgentToggle {
    pub fn new(enabled: bool) -> Self {
        Self { enabled }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_value_means_enabled() {
        assert!(enabled_from_setting(None));
        assert!(enabled_from_setting(Some("")));
        assert!(enabled_from_setting(Some("   ")));
    }

    #[test]
    fn only_explicit_off_values_disable() {
        for value in ["false", "FALSE", "0", "off", " no "] {
            assert!(!enabled_from_setting(Some(value)), "{value} 应视为关闭");
        }
        for value in ["true", "1", "on", "yes", "garbage"] {
            assert!(enabled_from_setting(Some(value)), "{value} 应视为开启");
        }
    }

    #[test]
    fn writes_canonical_values() {
        assert_eq!(setting_value(true), "true");
        assert_eq!(setting_value(false), "false");
        // 写出去的值必须能读回来，否则「保存成功但没生效」这种问题查起来最费时间。
        assert!(enabled_from_setting(Some(setting_value(true))));
        assert!(!enabled_from_setting(Some(setting_value(false))));
    }
}
