use serde::{Deserialize, Serialize};

/// 五个数据域开关存在 `app_settings` 的这一个键下（一个 JSON 值，原子读写）。
pub const DATA_SCOPES_KEY: &str = "agent.data_scopes";

/// 数据域开关：MCP 工具按域裁剪，关闭的域既不列出工具也不返回内容。
///
/// 缺省全开。缺字段按 `true` 处理——旧版本写下的 JSON 少一个键时，宁可多给模型看，
/// 也不要因为解析失败把用户的整个数据面静默关掉。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DataScopes {
    pub captures: bool,
    pub tasks: bool,
    pub inbox: bool,
    pub repos: bool,
    /// 只影响 `get_inbox_message` 的 `body`，不影响标题、摘要与链接。
    pub email_body: bool,
}

impl Default for DataScopes {
    fn default() -> Self {
        Self {
            captures: true,
            tasks: true,
            inbox: true,
            repos: true,
            email_body: true,
        }
    }
}

impl DataScopes {
    pub fn to_json(&self) -> String {
        // 结构体只有五个布尔字段，序列化不会失败；真失败了也不该让保存动作崩掉。
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }

    /// 从设置原文解析。坏 JSON 回默认全开并写 stderr：
    /// MCP 子进程没有界面，日志是唯一能看到「开关读坏了」的地方。
    pub fn from_setting(value: Option<&str>) -> Self {
        let Some(value) = value else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(value) {
            Ok(scopes) => scopes,
            Err(error) => {
                eprintln!("[tomatodesk] 数据域开关解析失败，按全开处理：{error}");
                Self::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_everything_enabled() {
        let scopes = DataScopes::default();
        assert_eq!(
            DataScopes::from_setting(None),
            scopes,
            "空库必须与显式全开等价"
        );
        assert!(
            scopes.captures && scopes.tasks && scopes.inbox && scopes.repos && scopes.email_body
        );
    }

    #[test]
    fn round_trips_through_json_with_camel_case_keys() {
        let scopes = DataScopes {
            captures: false,
            tasks: true,
            inbox: false,
            repos: true,
            email_body: false,
        };
        let json = scopes.to_json();
        assert!(json.contains("\"emailBody\":false"));
        assert!(!json.contains("email_body"));
        assert_eq!(DataScopes::from_setting(Some(&json)), scopes);
    }

    #[test]
    fn missing_keys_fall_back_to_enabled() {
        let scopes = DataScopes::from_setting(Some(r#"{"captures":false}"#));
        assert!(!scopes.captures);
        assert!(scopes.tasks);
        assert!(scopes.inbox);
        assert!(scopes.repos);
        assert!(scopes.email_body);
    }

    #[test]
    fn broken_json_falls_back_to_default() {
        assert_eq!(
            DataScopes::from_setting(Some("{not json")),
            DataScopes::default()
        );
    }
}
