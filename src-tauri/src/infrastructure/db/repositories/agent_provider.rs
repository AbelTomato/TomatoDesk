use rusqlite::{OptionalExtension, Row, params};

use crate::{
    domain::agent::{McpInjection, ProbeStatus, Provider, ProviderEndpoint, ProviderKind},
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

const PROVIDER_FIELDS: &str = "id, kind, label, command, args_json, cwd, endpoint, mcp_injection, \
     readonly, enabled, probe_status, last_error, created_at, updated_at";

impl AgentProviderRepository {
    pub(crate) fn new(database: Database) -> Self {
        Self { database }
    }

    /// 存在即更新描述符字段，但不覆盖探测结果——探测是独立动作，不能被一次 upsert 抹掉。
    pub fn upsert(&self, provider: &Provider) -> DbResult<()> {
        let args_json = serde_json::to_string(&provider.args)
            .map_err(|error| crate::infrastructure::db::DbError::InvalidData(error.to_string()))?;
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO agent_providers(
                     id, kind, label, command, args_json, cwd, endpoint, mcp_injection,
                     readonly, enabled, probe_status, last_error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(id) DO UPDATE SET
                     kind = excluded.kind,
                     label = excluded.label,
                     command = excluded.command,
                     args_json = excluded.args_json,
                     cwd = excluded.cwd,
                     endpoint = excluded.endpoint,
                     mcp_injection = excluded.mcp_injection,
                     readonly = excluded.readonly,
                     enabled = excluded.enabled,
                     updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
                params![
                    provider.id,
                    provider.kind.as_str(),
                    provider.label,
                    provider.command,
                    args_json,
                    provider.cwd,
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
    ))
}

fn decode_provider(row: RawProvider) -> DbResult<Provider> {
    let args = serde_json::from_str::<Vec<String>>(&row.4).map_err(|error| {
        crate::infrastructure::db::DbError::InvalidData(format!("provider args_json: {error}"))
    })?;
    Ok(Provider {
        id: row.0,
        kind: parse_value::<ProviderKind>(row.1, "provider kind")?,
        label: row.2,
        command: row.3,
        args,
        cwd: row.5,
        endpoint: parse_value::<ProviderEndpoint>(row.6, "provider endpoint")?,
        mcp_injection: parse_value::<McpInjection>(row.7, "provider mcp injection")?,
        readonly: row.8,
        enabled: row.9,
        probe_status: parse_value::<ProbeStatus>(row.10, "provider probe status")?,
        last_error: row.11,
        created_at: row.12,
        updated_at: row.13,
    })
}
