use crate::{
    domain::agent::{
        AGENT_ENABLED_KEY, DATA_SCOPES_KEY, DataScopes, enabled_from_setting, setting_value,
    },
    infrastructure::db::Database,
};

use super::session::AgentError;

/// 对话 Agent 的总开关。读失败按开启处理：开关读坏了不该把整个功能静默关掉。
pub fn agent_enabled(database: &Database) -> Result<bool, AgentError> {
    let raw = database.settings().get(AGENT_ENABLED_KEY)?;
    Ok(enabled_from_setting(raw.as_deref()))
}

/// 落库并返回生效值。写失败必须让调用方看到——否则界面显示「已关闭」而实际还开着。
pub fn save_agent_enabled(database: &Database, enabled: bool) -> Result<bool, AgentError> {
    database
        .settings()
        .set(AGENT_ENABLED_KEY, setting_value(enabled))?;
    Ok(enabled)
}

/// 读数据域开关。没有这一行就是默认全开，不写库。
pub fn data_scopes(database: &Database) -> Result<DataScopes, AgentError> {
    let raw = database.settings().get(DATA_SCOPES_KEY)?;
    Ok(DataScopes::from_setting(raw.as_deref()))
}

/// 保存五个开关：一个键一个 JSON，避免「三个开了两个没开」的中间状态。
pub fn save_data_scopes(database: &Database, scopes: DataScopes) -> Result<DataScopes, AgentError> {
    database
        .settings()
        .set(DATA_SCOPES_KEY, &scopes.to_json())?;
    Ok(scopes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_database_reads_as_all_enabled() {
        let database = Database::in_memory().expect("内存库");
        assert_eq!(
            data_scopes(&database).expect("读开关"),
            DataScopes::default()
        );
    }

    #[test]
    fn saved_scopes_round_trip() {
        let database = Database::in_memory().expect("内存库");
        let scopes = DataScopes {
            captures: false,
            tasks: true,
            inbox: false,
            repos: true,
            email_body: false,
        };
        assert_eq!(save_data_scopes(&database, scopes).expect("保存"), scopes);
        assert_eq!(data_scopes(&database).expect("读开关"), scopes);
    }

    #[test]
    fn broken_value_falls_back_to_all_enabled() {
        let database = Database::in_memory().expect("内存库");
        database
            .settings()
            .set(DATA_SCOPES_KEY, "{broken")
            .expect("写坏值");
        assert_eq!(
            data_scopes(&database).expect("读开关"),
            DataScopes::default()
        );
    }

    #[test]
    fn agent_is_enabled_by_default_and_round_trips() {
        let database = Database::in_memory().expect("内存库");
        // 升级上来的库没有这一行：默认开着，不能把功能藏起来。
        assert!(agent_enabled(&database).expect("读开关"));

        assert!(!save_agent_enabled(&database, false).expect("保存"));
        assert!(!agent_enabled(&database).expect("读开关"));

        assert!(save_agent_enabled(&database, true).expect("保存"));
        assert!(agent_enabled(&database).expect("读开关"));
    }

    #[test]
    fn broken_agent_value_stays_enabled() {
        let database = Database::in_memory().expect("内存库");
        database
            .settings()
            .set(AGENT_ENABLED_KEY, "whatever")
            .expect("写坏值");
        assert!(agent_enabled(&database).expect("读开关"));
    }
}
