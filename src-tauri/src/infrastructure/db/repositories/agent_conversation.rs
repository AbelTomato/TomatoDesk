use rusqlite::{OptionalExtension, Row, params};
use uuid::Uuid;

use crate::{
    domain::agent::{Conversation, ConversationSummary, NewConversation},
    infrastructure::db::{Database, DbError, DbResult},
};

/// 会话仓储。
///
/// `provider_id` 是弱关联：描述符可以整体替换，历史会话不该被级联删掉。
pub struct AgentConversationRepository {
    database: Database,
}

const CONVERSATION_FIELDS: &str =
    "id, provider_id, model, acp_session_id, title, last_message_at, created_at";

impl AgentConversationRepository {
    pub(crate) fn new(database: Database) -> Self {
        Self { database }
    }

    pub fn create(&self, conversation: NewConversation) -> DbResult<Conversation> {
        let id = Uuid::new_v4().to_string();
        let title = if conversation.title.trim().is_empty() {
            "新对话".to_owned()
        } else {
            conversation.title.trim().to_owned()
        };
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO agent_conversations(id, provider_id, model, title)
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, conversation.provider_id, conversation.model, title],
            )?;
            get_conversation(connection, &id)?.ok_or(DbError::NotFound("agent conversation"))
        })
    }

    pub fn get(&self, id: &str) -> DbResult<Option<Conversation>> {
        self.database
            .with_connection(|connection| get_conversation(connection, id))
    }

    /// 左栏列表：最近有消息的排前面；从没说过话的按创建时间排。
    pub fn list(&self, limit: u32) -> DbResult<Vec<ConversationSummary>> {
        let limit = limit.clamp(1, 200);
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT id, provider_id, model, title, last_message_at, created_at
                 FROM agent_conversations
                 ORDER BY COALESCE(last_message_at, created_at) DESC, id DESC
                 LIMIT ?1",
            )?;
            let rows = statement.query_map([limit], |row| {
                Ok(ConversationSummary {
                    id: row.get(0)?,
                    provider_id: row.get(1)?,
                    model: row.get(2)?,
                    title: row.get(3)?,
                    last_message_at: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    /// 所有会话的 `(id, provider_id)`，不分页。
    ///
    /// 沙箱清理拿它当白名单：`list` 只取最近若干条，用它判断会把老会话的目录
    /// 当成孤儿删掉——那正是最不该删的一批。
    pub fn all_refs(&self) -> DbResult<Vec<(String, String)>> {
        self.database.with_connection(|connection| {
            let mut statement =
                connection.prepare("SELECT id, provider_id FROM agent_conversations")?;
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    /// 握手成功后回填 harness 侧的会话 id，只用于排查与日志。
    pub fn set_session_id(&self, id: &str, session_id: Option<&str>) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "UPDATE agent_conversations SET acp_session_id = ?2 WHERE id = ?1",
                params![id, session_id],
            )?;
            Ok(())
        })
    }

    /// 首条消息定标题：取用户原话的前若干字，省掉一次模型调用。
    pub fn adopt_title_from_first_message(&self, id: &str, text: &str) -> DbResult<()> {
        let title = first_line(text);
        if title.is_empty() {
            return Ok(());
        }
        self.database.with_connection(|connection| {
            connection.execute(
                "UPDATE agent_conversations
                 SET title = ?2
                 WHERE id = ?1 AND title = '新对话'",
                params![id, title],
            )?;
            Ok(())
        })
    }

    pub fn delete(&self, id: &str) -> DbResult<()> {
        // 消息与分片靠外键级联删除（迁移里声明了 ON DELETE CASCADE）。
        self.database.with_connection(|connection| {
            connection.execute("DELETE FROM agent_conversations WHERE id = ?1", [id])?;
            Ok(())
        })
    }
}

fn get_conversation(connection: &rusqlite::Connection, id: &str) -> DbResult<Option<Conversation>> {
    let conversation = connection
        .query_row(
            &format!("SELECT {CONVERSATION_FIELDS} FROM agent_conversations WHERE id = ?1"),
            [id],
            raw_conversation,
        )
        .optional()?;
    Ok(conversation)
}

fn raw_conversation(row: &Row<'_>) -> rusqlite::Result<Conversation> {
    Ok(Conversation {
        id: row.get(0)?,
        provider_id: row.get(1)?,
        model: row.get(2)?,
        acp_session_id: row.get(3)?,
        title: row.get(4)?,
        last_message_at: row.get(5)?,
        created_at: row.get(6)?,
    })
}

/// 标题取首行、去空白、最多 24 个字符；不截断到半个字之外。
fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    let mut title = String::new();
    for character in line.chars().take(24) {
        title.push(character);
    }
    if line.chars().count() > 24 {
        title.push('…');
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_uses_first_line_and_caps_length() {
        assert_eq!(first_line("  第一行\n第二行 "), "第一行");
        assert_eq!(first_line(""), "");
        let long = "字".repeat(40);
        let title = first_line(&long);
        assert_eq!(title.chars().count(), 25);
        assert!(title.ends_with('…'));
    }
}
