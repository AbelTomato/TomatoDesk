use rusqlite::{OptionalExtension, Row, params};

use crate::{
    domain::agent::{
        HarnessKind, McpInjection, ProbeStatus, Provider, ProviderEndpoint, ProviderEnv,
        ProviderKind,
    },
    infrastructure::db::{Database, DbResult},
};

use super::parse_value;

/// harness 描述符仓储。
///
/// 描述符本身不含密钥，可以整份落库；`probe_status` 与 `last_error` 是探测结果，
/// 每次探测覆盖写，不做历史。
pub struct AgentProviderRepository {
    database: Database,
}

const PROVIDER_FIELDS: &str = "id, kind, harness, label, command, args_json, cwd, env_json, \
     endpoint, mcp_injection, readonly, enabled, probe_status, last_error, created_at, updated_at";

impl AgentProviderRepository {
    pub(crate) fn new(database: Database) -> Self {
        Self { database }
    }

    /// 存在即更新描述符字段，但不覆盖探测结果——探测是独立动作，不能被一次 upsert 抹掉。
    ///
    /// 密钥校验在领域层（`Provider::validate`），这里不重复实现：
    /// 写入口有两条（命令层与内置播种），校验只能有一份。
    pub fn upsert(&self, provider: &Provider) -> DbResult<()> {
        let args_json = serde_json::to_string(&provider.args)
            .map_err(|error| crate::infrastructure::db::DbError::InvalidData(error.to_string()))?;
        let env_json = serde_json::to_string(&provider.env)
            .map_err(|error| crate::infrastructure::db::DbError::InvalidData(error.to_string()))?;
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO agent_providers(
                     id, kind, harness, label, command, args_json, cwd, env_json, endpoint,
                     mcp_injection, readonly, enabled, probe_status, last_error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(id) DO UPDATE SET
                     kind = excluded.kind,
                     harness = excluded.harness,
                     label = excluded.label,
                     command = excluded.command,
                     args_json = excluded.args_json,
                     cwd = excluded.cwd,
                     env_json = excluded.env_json,
                     endpoint = excluded.endpoint,
                     mcp_injection = excluded.mcp_injection,
                     readonly = excluded.readonly,
                     enabled = excluded.enabled,
                     updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
                params![
                    provider.id,
                    provider.kind.as_str(),
                    provider.harness.as_str(),
                    provider.label,
                    provider.command,
                    args_json,
                    provider.cwd,
                    env_json,
                    provider.endpoint.as_str(),
                    provider.mcp_injection.as_str(),
                    provider.readonly,
                    provider.enabled,
                    provider.probe_status.as_str(),
                    provider.last_error,
                ],
            )?;
            Ok(())
        })
    }

    /// 只在 id 不存在时写入，不清空、不覆盖用户改过的命令与开关。
    ///
    /// 内置描述符用这条：升级带来的新默认值不该把用户手改的配置冲掉。
    pub fn insert_if_absent(&self, provider: &Provider) -> DbResult<bool> {
        let args_json = serde_json::to_string(&provider.args)
            .map_err(|error| crate::infrastructure::db::DbError::InvalidData(error.to_string()))?;
        let env_json = serde_json::to_string(&provider.env)
            .map_err(|error| crate::infrastructure::db::DbError::InvalidData(error.to_string()))?;
        self.database.with_connection(|connection| {
            let inserted = connection.execute(
                "INSERT INTO agent_providers(
                     id, kind, harness, label, command, args_json, cwd, env_json, endpoint,
                     mcp_injection, readonly, enabled, probe_status, last_error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(id) DO NOTHING",
                params![
                    provider.id,
                    provider.kind.as_str(),
                    provider.harness.as_str(),
                    provider.label,
                    provider.command,
                    args_json,
                    provider.cwd,
                    env_json,
                    provider.endpoint.as_str(),
                    provider.mcp_injection.as_str(),
                    provider.readonly,
                    provider.enabled,
                    provider.probe_status.as_str(),
                    provider.last_error,
                ],
            )?;
            Ok(inserted > 0)
        })
    }

    pub fn delete(&self, id: &str) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            let deleted = connection.execute("DELETE FROM agent_providers WHERE id = ?1", [id])?;
            Ok(deleted > 0)
        })
    }

    /// 有多少会话引用这条描述符。删描述符会让历史会话打不开，所以先问一句。
    pub fn conversation_count(&self, id: &str) -> DbResult<i64> {
        self.database.with_connection(|connection| {
            connection
                .query_row(
                    "SELECT COUNT(*) FROM agent_conversations WHERE provider_id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .map_err(Into::into)
        })
    }

    pub fn get(&self, id: &str) -> DbResult<Option<Provider>> {
        self.database.with_connection(|connection| {
            connection
                .query_row(
                    &format!("SELECT {PROVIDER_FIELDS} FROM agent_providers WHERE id = ?1"),
                    [id],
                    raw_provider,
                )
                .optional()?
                .map(decode_provider)
                .transpose()
        })
    }

    /// 探测只影响两个字段：状态与错误说明。
    pub fn set_probe(
        &self,
        id: &str,
        status: ProbeStatus,
        last_error: Option<&str>,
    ) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "UPDATE agent_providers
                 SET probe_status = ?2,
                     last_error = ?3,
                     updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE id = ?1",
                params![id, status.as_str(), last_error],
            )?;
            Ok(())
        })
    }

    pub fn list(&self) -> DbResult<Vec<Provider>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {PROVIDER_FIELDS} FROM agent_providers ORDER BY id"
            ))?;
            let rows = statement.query_map([], raw_provider)?;
            rows.map(|row| decode_provider(row?)).collect()
        })
    }
}

type RawProvider = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    bool,
    bool,
    String,
    Option<String>,
    String,
    String,
);

fn raw_provider(row: &Row<'_>) -> rusqlite::Result<RawProvider> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
        row.get(11)?,
        row.get(12)?,
        row.get(13)?,
        row.get(14)?,
        row.get(15)?,
    ))
}

fn decode_provider(row: RawProvider) -> DbResult<Provider> {
    let args = serde_json::from_str::<Vec<String>>(&row.5).map_err(|error| {
        crate::infrastructure::db::DbError::InvalidData(format!("provider args_json: {error}"))
    })?;
    // 坏掉的 env_json 不能连累整条描述符：忽略掉它，用户至少还能看到并修改命令。
    let env = serde_json::from_str::<Vec<ProviderEnv>>(&row.7).unwrap_or_default();
    Ok(Provider {
        id: row.0,
        kind: parse_value::<ProviderKind>(row.1, "provider kind")?,
        harness: parse_value::<HarnessKind>(row.2, "provider harness")?,
        label: row.3,
        command: row.4,
        args,
        cwd: row.6,
        env,
        endpoint: parse_value::<ProviderEndpoint>(row.8, "provider endpoint")?,
        mcp_injection: parse_value::<McpInjection>(row.9, "provider mcp injection")?,
        readonly: row.10,
        enabled: row.11,
        probe_status: parse_value::<ProbeStatus>(row.12, "provider probe status")?,
        last_error: row.13,
        created_at: row.14,
        updated_at: row.15,
    })
}
