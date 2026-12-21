use chrono::{SecondsFormat, Utc};
use rusqlite::{OptionalExtension, Row, params};
use uuid::Uuid;

use crate::{
    domain::{ApprovalRequest, ApprovalSource, ApprovalStatus, NewApprovalRequest, SideEffect},
    infrastructure::db::{Database, DbError, DbResult},
};

use super::parse_value;

const APPROVAL_FIELDS: &str = "id, conversation_id, session_id, source, tool_name, title, \
     arguments_json, side_effect, status, created_at, resolved_at, expires_at, result_json";

pub struct ApprovalRepository {
    database: Database,
}

impl ApprovalRepository {
    pub(crate) fn new(database: Database) -> Self {
        Self { database }
    }

    pub fn create(&self, draft: NewApprovalRequest) -> DbResult<ApprovalRequest> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now();
        let created_at = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        let expires_at = (now + chrono::Duration::seconds(draft.ttl_secs.max(1)))
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO approval_requests(
                     id, conversation_id, session_id, source, tool_name, title, arguments_json,
                     side_effect, status, created_at, expires_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9, ?10)",
                params![
                    id,
                    draft.conversation_id,
                    draft.session_id,
                    draft.source.as_str(),
                    draft.tool_name,
                    draft.title,
                    draft.arguments_json,
                    draft.side_effect.as_str(),
                    created_at,
                    expires_at,
                ],
            )?;
            get_approval(connection, &id)?.ok_or(DbError::NotFound("approval"))
        })
    }

    pub fn get(&self, id: &str) -> DbResult<Option<ApprovalRequest>> {
        self.database
            .with_connection(|connection| get_approval(connection, id))
    }

    /// 待批队列：先到先批，按创建时间正序。
    pub fn list_pending(&self) -> DbResult<Vec<ApprovalRequest>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {APPROVAL_FIELDS} FROM approval_requests
                 WHERE status = 'pending' ORDER BY created_at ASC, id ASC"
            ))?;
            let rows = statement.query_map([], raw_approval)?;
            rows.map(|row| decode_approval(row?))
                .collect::<DbResult<Vec<_>>>()
        })
    }

    /// 把待批单置为终态；只允许 `pending` 迁移，返回 `None` 表示已被处理或不存在。
    pub fn resolve(
        &self,
        id: &str,
        status: ApprovalStatus,
        result_json: Option<&str>,
    ) -> DbResult<Option<ApprovalRequest>> {
        let resolved_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        self.database.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE approval_requests
                    SET status = ?2, resolved_at = ?3, result_json = COALESCE(?4, result_json)
                  WHERE id = ?1 AND status = 'pending'",
                params![id, status.as_str(), resolved_at, result_json],
            )?;
            if changed == 0 {
                return Ok(None);
            }
            get_approval(connection, id)
        })
    }

    /// 记录审批通过后的执行结果（只写 `result_json`，不改状态）。
    pub fn set_result(&self, id: &str, result_json: &str) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "UPDATE approval_requests SET result_json = ?2 WHERE id = ?1",
                params![id, result_json],
            )?;
            Ok(())
        })
    }

    /// 会话取消、退出或删除时，把属于它的待批单统一置为过期。
    pub fn expire_conversation(&self, conversation_id: &str) -> DbResult<Vec<ApprovalRequest>> {
        self.database.with_connection(|connection| {
            let ids = {
                let mut statement = connection.prepare(
                    "SELECT id FROM approval_requests
                     WHERE conversation_id = ?1 AND status = 'pending'",
                )?;
                let rows = statement.query_map([conversation_id], |row| row.get::<_, String>(0))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            let resolved_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
            let mut expired = Vec::with_capacity(ids.len());
            for id in ids {
                let changed = connection.execute(
                    "UPDATE approval_requests SET status = 'expired', resolved_at = ?2
                      WHERE id = ?1 AND status = 'pending'",
                    params![id, resolved_at],
                )?;
                if changed > 0
                    && let Some(row) = get_approval(connection, &id)?
                {
                    expired.push(row);
                }
            }
            Ok(expired)
        })
    }

    /// 启动时回收上次进程残留的待批单：重启后没人能再批准它们。
    pub fn expire_all_pending(&self) -> DbResult<Vec<ApprovalRequest>> {
        self.database.with_connection(|connection| {
            let ids = {
                let mut statement = connection
                    .prepare("SELECT id FROM approval_requests WHERE status = 'pending'")?;
                let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            let resolved_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
            let mut expired = Vec::with_capacity(ids.len());
            for id in ids {
                let changed = connection.execute(
                    "UPDATE approval_requests SET status = 'expired', resolved_at = ?2
                      WHERE id = ?1 AND status = 'pending'",
                    params![id, resolved_at],
                )?;
                if changed > 0
                    && let Some(row) = get_approval(connection, &id)?
                {
                    expired.push(row);
                }
            }
            Ok(expired)
        })
    }
}

fn get_approval(connection: &rusqlite::Connection, id: &str) -> DbResult<Option<ApprovalRequest>> {
    connection
        .query_row(
            &format!("SELECT {APPROVAL_FIELDS} FROM approval_requests WHERE id = ?1"),
            [id],
            raw_approval,
        )
        .optional()?
        .map(decode_approval)
        .transpose()
}

type RawApproval = (
    String,
    String,
    Option<String>,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    Option<String>,
);

fn raw_approval(row: &Row<'_>) -> rusqlite::Result<RawApproval> {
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
    ))
}

fn decode_approval(row: RawApproval) -> DbResult<ApprovalRequest> {
    let (
        id,
        conversation_id,
        session_id,
        source,
        tool_name,
        title,
        arguments_json,
        side_effect,
        status,
        created_at,
        resolved_at,
        expires_at,
        result_json,
    ) = row;
    Ok(ApprovalRequest {
        id,
        conversation_id,
        session_id,
        source: parse_value::<ApprovalSource>(source, "approval.source")?,
        tool_name,
        title,
        arguments_json,
        side_effect: parse_value::<SideEffect>(side_effect, "approval.side_effect")?,
        status: parse_value::<ApprovalStatus>(status, "approval.status")?,
        created_at,
        resolved_at,
        expires_at,
        result_json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(conversation_id: &str) -> NewApprovalRequest {
        NewApprovalRequest {
            conversation_id: conversation_id.to_owned(),
            session_id: Some("s1".into()),
            source: ApprovalSource::McpTool,
            tool_name: "create_task".into(),
            title: "新建待办「整理周报」".into(),
            arguments_json: r#"{"title":"整理周报"}"#.into(),
            side_effect: SideEffect::Write,
            ttl_secs: 300,
        }
    }

    #[test]
    fn create_then_resolve_only_once() {
        let database = Database::in_memory().unwrap();
        database.migrate().unwrap();
        let repo = database.approvals();
        let created = repo.create(draft("c1")).unwrap();
        assert_eq!(created.status, ApprovalStatus::Pending);
        assert_eq!(repo.list_pending().unwrap(), vec![created.clone()]);

        let approved = repo
            .resolve(
                &created.id,
                ApprovalStatus::Approved,
                Some(r#"{"taskId":"t1"}"#),
            )
            .unwrap()
            .expect("first resolve wins");
        assert_eq!(approved.status, ApprovalStatus::Approved);
        assert!(approved.resolved_at.is_some());
        assert_eq!(approved.result_json.as_deref(), Some(r#"{"taskId":"t1"}"#));
        assert!(
            repo.resolve(&created.id, ApprovalStatus::Rejected, None)
                .unwrap()
                .is_none(),
            "terminal rows cannot be resolved again"
        );
        assert!(repo.list_pending().unwrap().is_empty());
    }

    #[test]
    fn expire_conversation_only_touches_its_pending_rows() {
        let database = Database::in_memory().unwrap();
        database.migrate().unwrap();
        let repo = database.approvals();
        let first = repo.create(draft("c1")).unwrap();
        let second = repo.create(draft("c1")).unwrap();
        let other = repo.create(draft("c2")).unwrap();
        repo.resolve(&second.id, ApprovalStatus::Approved, None)
            .unwrap();

        let expired = repo.expire_conversation("c1").unwrap();
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].id, first.id);
        assert_eq!(expired[0].status, ApprovalStatus::Expired);
        assert_eq!(repo.list_pending().unwrap(), vec![other]);
    }
}
