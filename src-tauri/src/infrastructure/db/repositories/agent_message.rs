use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter, types::Value};
use uuid::Uuid;

use crate::{
    domain::agent::{
        Message, MessagePart, MessagePartKind, MessageRole, MessageStatus, NewMessage,
    },
    infrastructure::db::{Database, DbError, DbResult},
};

use super::parse_value;

/// 消息与分片仓储。
///
/// 分片与消息放在同一个仓储里：分片永远跟着一条消息写，拆成两个仓储只会多一次
/// 连接锁与事务边界，换不来任何独立性。
pub struct AgentMessageRepository {
    database: Database,
}

const MESSAGE_FIELDS: &str = "id, conversation_id, seq, role, content, status, stop_reason, \
     error_code, created_at";

impl AgentMessageRepository {
    pub(crate) fn new(database: Database) -> Self {
        Self { database }
    }

    /// 写一条消息。`seq` 在事务里取 `MAX(seq) + 1`，并发写同一会话也不会撞号。
    pub fn create(&self, message: NewMessage) -> DbResult<Message> {
        let id = Uuid::new_v4().to_string();
        self.database.with_transaction(|transaction| {
            let next_seq: i64 = transaction.query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM agent_messages WHERE conversation_id = ?1",
                [&message.conversation_id],
                |row| row.get(0),
            )?;
            transaction.execute(
                "INSERT INTO agent_messages(id, conversation_id, seq, role, content, status)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    id,
                    message.conversation_id,
                    next_seq,
                    message.role.as_str(),
                    message.content,
                    message.status.as_str(),
                ],
            )?;
            // 会话排序看这条时间：新建消息即「最近活动」。
            transaction.execute(
                "UPDATE agent_conversations
                 SET last_message_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE id = ?1",
                [&message.conversation_id],
            )?;
            get_message(transaction, &id)?.ok_or(DbError::NotFound("agent message"))
        })
    }

    pub fn get(&self, id: &str) -> DbResult<Option<Message>> {
        self.database.with_connection(|connection| {
            let message = get_message(connection, id)?;
            match message {
                Some(mut message) => {
                    let id = message.id.clone();
                    let mut parts = list_parts(connection, std::slice::from_ref(&id))?;
                    message.parts = parts.remove(&id).unwrap_or_default();
                    Ok(Some(message))
                }
                None => Ok(None),
            }
        })
    }

    /// 追加一个分片，序号在事务里取 `MAX(ordinal) + 1`。
    ///
    /// 工具调用与结果按到达顺序追加；正文与思考不进分片表（它们已经拼在 `content` 里）。
    pub fn append_part(
        &self,
        message_id: &str,
        kind: MessagePartKind,
        payload_json: &str,
    ) -> DbResult<()> {
        let id = Uuid::new_v4().to_string();
        self.database.with_transaction(|transaction| {
            let next_ordinal: i64 = transaction.query_row(
                "SELECT COALESCE(MAX(ordinal), 0) + 1 FROM agent_message_parts WHERE message_id = ?1",
                [message_id],
                |row| row.get(0),
            )?;
            transaction.execute(
                "INSERT INTO agent_message_parts(id, message_id, ordinal, kind, payload_json)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, message_id, next_ordinal, kind.as_str(), payload_json],
            )?;
            Ok(())
        })
    }

    /// 收尾：写入最终正文与状态。正常结束、取消、失败都走这里，避免三套写法。
    pub fn finalize(
        &self,
        id: &str,
        status: MessageStatus,
        content: &str,
        stop_reason: Option<&str>,
        error_code: Option<&str>,
    ) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "UPDATE agent_messages
                 SET status = ?2, content = ?3, stop_reason = ?4, error_code = ?5
                 WHERE id = ?1",
                params![id, status.as_str(), content, stop_reason, error_code],
            )?;
            Ok(())
        })
    }

    /// 取最近 `limit` 条，按 `seq` 升序返回。
    ///
    /// 先倒序取窗口再翻转：长会话里「最近 80 条」是常态，正序取前 N 条会拿到最旧的。
    pub fn recent(&self, conversation_id: &str, limit: u32) -> DbResult<Vec<Message>> {
        let limit = limit.clamp(1, 500);
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {MESSAGE_FIELDS} FROM agent_messages
                 WHERE conversation_id = ?1
                 ORDER BY seq DESC
                 LIMIT ?2"
            ))?;
            let rows = statement.query_map(params![conversation_id, limit], raw_message)?;
            let mut messages = rows
                .map(|row| decode_message(row?))
                .collect::<DbResult<Vec<_>>>()?;
            messages.reverse();

            let ids = messages
                .iter()
                .map(|message| message.id.clone())
                .collect::<Vec<_>>();
            let mut parts = list_parts(connection, &ids)?;
            for message in messages.iter_mut() {
                if let Some(found) = parts.remove(&message.id) {
                    message.parts = found;
                }
            }
            Ok(messages)
        })
    }

    /// 首轮问答：最早一条用户消息，加上它之后第一条有正文的助手回复。
    ///
    /// 不用 `recent`：重试会把新消息排在后面，取窗口可能拿到第二轮；标题总结只看
    /// 首轮。失败且没有正文的助手消息跳过；取消留下的半截回复让位给重试成功的完整
    /// 回复，只有确实没有完整回复时才退而用半截回复。
    pub fn first_turn(&self, conversation_id: &str) -> DbResult<Vec<Message>> {
        self.database.with_connection(|connection| {
            let user = connection
                .query_row(
                    &format!(
                        "SELECT {MESSAGE_FIELDS} FROM agent_messages
                         WHERE conversation_id = ?1 AND role = 'user'
                         ORDER BY seq ASC LIMIT 1"
                    ),
                    [conversation_id],
                    raw_message,
                )
                .optional()?;
            let Some(user) = user else {
                return Ok(Vec::new());
            };
            let user = decode_message(user)?;
            let assistant = connection
                .query_row(
                    &format!(
                        "SELECT {MESSAGE_FIELDS} FROM agent_messages
                         WHERE conversation_id = ?1 AND role = 'assistant' AND seq > ?2
                           AND status IN ('complete', 'interrupted')
                           AND length(trim(content)) > 0
                         ORDER BY CASE status WHEN 'complete' THEN 0 ELSE 1 END, seq ASC
                         LIMIT 1"
                    ),
                    params![conversation_id, user.seq],
                    raw_message,
                )
                .optional()?;
            let mut messages = vec![user];
            if let Some(assistant) = assistant {
                messages.push(decode_message(assistant)?);
            }
            Ok(messages)
        })
    }

    /// 会话里第一条「完整完成且有正文」的助手回复 id。
    ///
    /// 自动标题总结只认这一条：首轮失败或取消后重试成功的那条也算；后续轮次的
    /// 回复永远不是第一条，所以不会重复触发。
    pub fn first_completed_reply_id(&self, conversation_id: &str) -> DbResult<Option<String>> {
        self.database.with_connection(|connection| {
            connection
                .query_row(
                    "SELECT id FROM agent_messages
                     WHERE conversation_id = ?1 AND role = 'assistant' AND status = 'complete'
                       AND length(trim(content)) > 0
                     ORDER BY seq ASC LIMIT 1",
                    [conversation_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(Into::into)
        })
    }

    /// 启动时把残留的 `streaming` 改成 `interrupted`，返回改动条数。
    ///
    /// 多这一次写，换掉「永远转圈的幽灵消息」。
    pub fn interrupt_streaming(&self) -> DbResult<usize> {
        self.database.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE agent_messages
                 SET status = 'interrupted', error_code = 'interrupted_by_restart'
                 WHERE status = 'streaming'",
                [],
            )?;
            Ok(changed)
        })
    }
}

fn get_message(connection: &Connection, id: &str) -> DbResult<Option<Message>> {
    let message = connection
        .query_row(
            &format!("SELECT {MESSAGE_FIELDS} FROM agent_messages WHERE id = ?1"),
            [id],
            raw_message,
        )
        .optional()?;
    message.map(decode_message).transpose()
}

fn list_parts(
    connection: &Connection,
    message_ids: &[String],
) -> DbResult<HashMap<String, Vec<MessagePart>>> {
    let mut grouped: HashMap<String, Vec<MessagePart>> = HashMap::new();
    if message_ids.is_empty() {
        return Ok(grouped);
    }
    // 一次查完所有分片，避免每条消息一次查询（长会话下是 80 次）。
    let placeholders = std::iter::repeat_n("?", message_ids.len())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT id, message_id, ordinal, kind, payload_json
         FROM agent_message_parts
         WHERE message_id IN ({placeholders})
         ORDER BY message_id, ordinal"
    );
    let values = message_ids.iter().map(|id| Value::Text(id.clone()));
    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(values), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;
    for row in rows {
        let (id, message_id, ordinal, kind, payload_json) = row?;
        grouped
            .entry(message_id.clone())
            .or_default()
            .push(MessagePart {
                id,
                message_id,
                ordinal,
                kind: parse_value::<MessagePartKind>(kind, "message part kind")?,
                payload_json,
            });
    }
    Ok(grouped)
}

type RawMessage = (
    String,
    String,
    i64,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
);

fn raw_message(row: &Row<'_>) -> rusqlite::Result<RawMessage> {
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
    ))
}

fn decode_message(row: RawMessage) -> DbResult<Message> {
    Ok(Message {
        id: row.0,
        conversation_id: row.1,
        seq: row.2,
        role: parse_value::<MessageRole>(row.3, "message role")?,
        content: row.4,
        status: parse_value::<MessageStatus>(row.5, "message status")?,
        stop_reason: row.6,
        error_code: row.7,
        created_at: row.8,
        parts: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::agent::{
            HarnessKind, McpInjection, NewConversation, ProbeStatus, Provider, ProviderEndpoint,
            ProviderKind,
        },
        infrastructure::db::Database,
    };

    fn seed_conversation(database: &Database) -> String {
        let provider = Provider {
            id: "fake".into(),
            kind: ProviderKind::Acp,
            harness: HarnessKind::Custom,
            label: "假 Agent".into(),
            command: "fake-acp-agent".into(),
            args: vec![],
            cwd: "C:/tmp/sandbox".into(),
            env: Vec::new(),
            endpoint: ProviderEndpoint::Chat,
            mcp_injection: McpInjection::Acp,
            readonly: true,
            enabled: true,
            probe_status: ProbeStatus::Unknown,
            last_error: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        database
            .agent_providers()
            .upsert(&provider)
            .expect("provider");
        database
            .agent_conversations()
            .create(NewConversation {
                provider_id: "fake".into(),
                model: "fake-model".into(),
                title: "新对话".into(),
            })
            .expect("conversation")
            .id
    }

    fn message(conversation_id: &str, role: MessageRole, status: MessageStatus) -> NewMessage {
        NewMessage {
            conversation_id: conversation_id.into(),
            role,
            content: String::new(),
            status,
        }
    }

    #[test]
    fn seq_is_monotonic_and_conversation_is_touched() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database);

        let first = database
            .agent_messages()
            .create(message(
                &conversation_id,
                MessageRole::User,
                MessageStatus::Complete,
            ))
            .expect("first");
        let second = database
            .agent_messages()
            .create(message(
                &conversation_id,
                MessageRole::Assistant,
                MessageStatus::Streaming,
            ))
            .expect("second");

        assert_eq!(first.seq, 1);
        assert_eq!(second.seq, 2);
        let conversation = database
            .agent_conversations()
            .get(&conversation_id)
            .expect("get")
            .expect("exists");
        assert!(
            conversation.last_message_at.is_some(),
            "新建消息要刷新最近活动时间"
        );
    }

    #[test]
    fn restart_marks_only_streaming_messages_as_interrupted() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database);
        let streaming = database
            .agent_messages()
            .create(message(
                &conversation_id,
                MessageRole::Assistant,
                MessageStatus::Streaming,
            ))
            .expect("streaming");
        let complete = database
            .agent_messages()
            .create(message(
                &conversation_id,
                MessageRole::Assistant,
                MessageStatus::Complete,
            ))
            .expect("complete");

        let changed = database
            .agent_messages()
            .interrupt_streaming()
            .expect("interrupt");
        assert_eq!(changed, 1);

        let streaming = database
            .agent_messages()
            .get(&streaming.id)
            .expect("get")
            .expect("exists");
        assert_eq!(streaming.status, MessageStatus::Interrupted);
        assert_eq!(
            streaming.error_code.as_deref(),
            Some("interrupted_by_restart")
        );

        let complete = database
            .agent_messages()
            .get(&complete.id)
            .expect("get")
            .expect("exists");
        assert_eq!(
            complete.status,
            MessageStatus::Complete,
            "已完成的消息不能被改写"
        );
    }

    #[test]
    fn recent_returns_the_window_in_ascending_order() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database);
        for index in 0..5 {
            let mut new_message =
                message(&conversation_id, MessageRole::User, MessageStatus::Complete);
            new_message.content = format!("第 {index} 条");
            database
                .agent_messages()
                .create(new_message)
                .expect("message");
        }

        let window = database
            .agent_messages()
            .recent(&conversation_id, 2)
            .expect("recent");
        assert_eq!(window.len(), 2);
        assert_eq!(window[0].content, "第 3 条");
        assert_eq!(window[1].content, "第 4 条");
        assert!(window[0].seq < window[1].seq, "返回顺序必须是升序");
    }

    #[test]
    fn first_turn_skips_failed_reply_and_ignores_later_turns() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database);
        let mut first_user = message(&conversation_id, MessageRole::User, MessageStatus::Complete);
        first_user.content = "第一问".into();
        database.agent_messages().create(first_user).expect("user");
        let failed = database
            .agent_messages()
            .create(message(
                &conversation_id,
                MessageRole::Assistant,
                MessageStatus::Failed,
            ))
            .expect("failed");
        database
            .agent_messages()
            .finalize(&failed.id, MessageStatus::Failed, "", None, Some("failed"))
            .expect("finalize failed");
        let mut retry_reply = message(
            &conversation_id,
            MessageRole::Assistant,
            MessageStatus::Complete,
        );
        retry_reply.content = "第一轮的回答".into();
        let retry_reply = database
            .agent_messages()
            .create(retry_reply)
            .expect("reply");
        let mut second_user = message(&conversation_id, MessageRole::User, MessageStatus::Complete);
        second_user.content = "第二问".into();
        database
            .agent_messages()
            .create(second_user)
            .expect("second user");
        let mut second_reply = message(
            &conversation_id,
            MessageRole::Assistant,
            MessageStatus::Complete,
        );
        second_reply.content = "第二轮的答案".into();
        database
            .agent_messages()
            .create(second_reply)
            .expect("second reply");

        let first = database
            .agent_messages()
            .first_turn(&conversation_id)
            .expect("first turn");
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].content, "第一问");
        assert_eq!(first[1].content, "第一轮的回答");
        // 自动总结只认第一条完成的回复：重试成功的那条；第二轮不参与。
        assert_eq!(
            database
                .agent_messages()
                .first_completed_reply_id(&conversation_id)
                .expect("first completed reply")
                .as_deref(),
            Some(retry_reply.id.as_str())
        );
    }

    #[test]
    fn first_turn_prefers_complete_reply_over_interrupted_partial() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database);
        let mut user = message(&conversation_id, MessageRole::User, MessageStatus::Complete);
        user.content = "讲一段长话".into();
        database.agent_messages().create(user).expect("user");
        let partial = database
            .agent_messages()
            .create(message(
                &conversation_id,
                MessageRole::Assistant,
                MessageStatus::Interrupted,
            ))
            .expect("partial");
        database
            .agent_messages()
            .finalize(
                &partial.id,
                MessageStatus::Interrupted,
                "半截回复",
                Some("cancelled"),
                None,
            )
            .expect("finalize partial");
        assert_eq!(
            database
                .agent_messages()
                .first_completed_reply_id(&conversation_id)
                .expect("first completed reply"),
            None,
            "取消留下的半截回复不算完成"
        );

        let mut retry = message(
            &conversation_id,
            MessageRole::Assistant,
            MessageStatus::Complete,
        );
        retry.content = "完整的回答".into();
        let retry = database
            .agent_messages()
            .create(retry)
            .expect("retry reply");

        let first = database
            .agent_messages()
            .first_turn(&conversation_id)
            .expect("first turn");
        assert_eq!(first.len(), 2);
        assert_eq!(first[1].content, "完整的回答");
        assert_eq!(
            database
                .agent_messages()
                .first_completed_reply_id(&conversation_id)
                .expect("first completed reply")
                .as_deref(),
            Some(retry.id.as_str())
        );
    }

    #[test]
    fn parts_keep_append_order() {
        let database = Database::in_memory().expect("db");
        let conversation_id = seed_conversation(&database);
        let message = database
            .agent_messages()
            .create(message(
                &conversation_id,
                MessageRole::Assistant,
                MessageStatus::Streaming,
            ))
            .expect("message");

        database
            .agent_messages()
            .append_part(
                &message.id,
                MessagePartKind::ToolCall,
                r#"{"toolCallId":"call-1"}"#,
            )
            .expect("call part");
        database
            .agent_messages()
            .append_part(
                &message.id,
                MessagePartKind::ToolResult,
                r#"{"status":"completed"}"#,
            )
            .expect("result part");
        database
            .agent_messages()
            .finalize(
                &message.id,
                MessageStatus::Complete,
                "正文",
                Some("end_turn"),
                None,
            )
            .expect("finalize");

        let stored = database
            .agent_messages()
            .get(&message.id)
            .expect("get")
            .expect("exists");
        assert_eq!(stored.content, "正文");
        assert_eq!(stored.stop_reason.as_deref(), Some("end_turn"));
        assert_eq!(stored.parts.len(), 2);
        assert_eq!(stored.parts[0].ordinal, 1);
        assert_eq!(stored.parts[0].kind, MessagePartKind::ToolCall);
        assert_eq!(stored.parts[1].ordinal, 2);
        assert_eq!(stored.parts[1].kind, MessagePartKind::ToolResult);
    }

    #[test]
    fn probe_status_is_not_overwritten_by_upsert() {
        let database = Database::in_memory().expect("db");
        seed_conversation(&database);
        database
            .agent_providers()
            .set_probe("fake", ProbeStatus::Missing, Some("未找到可执行文件"))
            .expect("probe");

        let provider = database
            .agent_providers()
            .get("fake")
            .expect("get")
            .expect("exists");
        assert_eq!(provider.probe_status, ProbeStatus::Missing);
        assert_eq!(provider.last_error.as_deref(), Some("未找到可执行文件"));
    }

    /// `not_installed` 是新加的一档：0015 之前 probe_status 的 CHECK 里没有它，
    /// 落库会被约束拒掉，探测结果看起来「写成功、读出来还是旧的」。
    #[test]
    fn not_installed_round_trips_through_the_check_constraint() {
        let database = Database::in_memory().expect("db");
        seed_conversation(&database);
        database
            .agent_providers()
            .set_probe("fake", ProbeStatus::NotInstalled, Some("还没下载"))
            .expect("probe");

        let provider = database
            .agent_providers()
            .get("fake")
            .expect("get")
            .expect("exists");
        assert_eq!(provider.probe_status, ProbeStatus::NotInstalled);
        assert_eq!(provider.last_error.as_deref(), Some("还没下载"));
    }
}
