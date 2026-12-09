use serde::{Deserialize, Serialize};

/// 数据域：MCP 工具按域裁剪。
///
/// v1.0.1 起不再给用户开关：内置 Agent 的定位就是工作站数据的默认消费者，
/// 关掉某几个域只会让人对着「工具消失」猜原因。结构体保留，是因为工具规格与
/// 快照组装都按域组织，留着它比把五个 `if` 拆散到各处更清楚。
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
