use crate::{
    domain::agent::{DATA_SCOPES_KEY, DataScopes},
    infrastructure::db::Database,
};

use super::session::AgentError;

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
}
