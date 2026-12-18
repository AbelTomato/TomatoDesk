use rusqlite::{OptionalExtension, Row, params};
use uuid::Uuid;

use crate::{
    domain::agent::{Conversation, ConversationSummary, NewConversation, TitleSource},
    infrastructure::db::{Database, DbError, DbResult},
};

/// 会话仓储。
///
/// `provider_id` 是弱关联：描述符可以整体替换，历史会话不该被级联删掉。
pub struct AgentConversationRepository {
    database: Database,
}

const CONVERSATION_FIELDS: &str =
    "id, provider_id, model, acp_session_id, title, last_message_at, created_at, title_source";
const SUMMARY_FIELDS: &str =
    "id, provider_id, model, title, last_message_at, created_at, title_source";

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
            let mut statement = connection.prepare(&format!(
                "SELECT {SUMMARY_FIELDS}
                 FROM agent_conversations
                 ORDER BY COALESCE(last_message_at, created_at) DESC, id DESC
                 LIMIT ?1"
            ))?;
            let rows = statement.query_map([limit], raw_summary)?;
            rows.map(|row| decode_summary(row?))
                .collect::<DbResult<Vec<_>>>()
        })
    }

    /// 单个会话的摘要投影。重命名与生成标题后返回给前端替换列表项。
    pub fn summary(&self, id: &str) -> DbResult<Option<ConversationSummary>> {
        self.database
            .with_connection(|connection| get_summary(connection, id))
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

    /// 切换会话模型，返回更新后的会话；会话不存在返回 `None`。
    ///
    /// 只改 `model`：harness 进程的回收由应用层负责，仓储不关心内存状态。
    pub fn set_model(&self, id: &str, model: &str) -> DbResult<Option<Conversation>> {
        self.database.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE agent_conversations SET model = ?2 WHERE id = ?1",
                params![id, model],
            )?;
            if changed == 0 {
                return Ok(None);
            }
            get_conversation(connection, id)
        })
    }

    /// 首条消息定标题：取用户原话的前若干字，省掉一次模型调用。
    ///
    /// 只在仍是默认占位时写：手动重命名或已经生成过标题的会话不会被它盖回去。
    pub fn adopt_title_from_first_message(&self, id: &str, text: &str) -> DbResult<()> {
        let title = first_line(text);
        if title.is_empty() {
            return Ok(());
        }
        self.database.with_connection(|connection| {
            connection.execute(
                "UPDATE agent_conversations
                 SET title = ?2
                 WHERE id = ?1 AND title = '新对话' AND title_source = 'first_message'",
                params![id, title],
            )?;
            Ok(())
        })
    }

    /// 手动重命名：标题与来源一起写，返回更新后的摘要；会话不存在返回 `None`。
    pub fn rename_title(&self, id: &str, title: &str) -> DbResult<Option<ConversationSummary>> {
        self.database.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE agent_conversations
                 SET title = ?2, title_source = 'manual'
                 WHERE id = ?1",
                params![id, title],
            )?;
            if changed == 0 {
                return Ok(None);
            }
            get_summary(connection, id)
        })
    }

    /// 写入模型生成的标题，返回是否真的写进去了。
    ///
    /// `allow_manual == false` 时带 `title_source != 'manual'` 条件：自动生成任务
    /// 可能在用户手动重命名之后才跑完，不能把手动标题覆盖掉。手动重新生成传 `true`。
    pub fn set_generated_title(&self, id: &str, title: &str, allow_manual: bool) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            let sql = if allow_manual {
                "UPDATE agent_conversations
                 SET title = ?2, title_source = 'generated'
                 WHERE id = ?1"
            } else {
                "UPDATE agent_conversations
                 SET title = ?2, title_source = 'generated'
                 WHERE id = ?1 AND title_source != 'manual'"
            };
            let changed = connection.execute(sql, params![id, title])?;
            Ok(changed > 0)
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

fn get_summary(
    connection: &rusqlite::Connection,
    id: &str,
) -> DbResult<Option<ConversationSummary>> {
    let summary = connection
        .query_row(
            &format!("SELECT {SUMMARY_FIELDS} FROM agent_conversations WHERE id = ?1"),
            [id],
            raw_summary,
        )
        .optional()?;
    summary.map(decode_summary).transpose()
}

type RawSummary = (
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    String,
);

fn raw_summary(row: &Row<'_>) -> rusqlite::Result<RawSummary> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
    ))
}

fn decode_summary(row: RawSummary) -> DbResult<ConversationSummary> {
    Ok(ConversationSummary {
        id: row.0,
        provider_id: row.1,
        model: row.2,
        title: row.3,
        last_message_at: row.4,
        created_at: row.5,
        title_source: row.6.parse::<TitleSource>().map_err(DbError::InvalidData)?,
    })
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
        title_source: row
            .get::<_, String>(7)?
            .parse::<TitleSource>()
            .map_err(|message| {
                rusqlite::Error::FromSqlConversionFailure(
                    7,
                    rusqlite::types::Type::Text,
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        message,
                    )),
                )
            })?,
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
    use crate::infrastructure::db::Database;

    fn seed(database: &Database) -> String {
        database
            .agent_conversations()
            .create(NewConversation {
                provider_id: "fake".into(),
                model: "m1".into(),
                title: "新对话".into(),
            })
            .expect("conversation")
            .id
    }

    #[test]
    fn title_uses_first_line_and_caps_length() {
        assert_eq!(first_line("  第一行\n第二行 "), "第一行");
        assert_eq!(first_line(""), "");
        let long = "字".repeat(40);
        let title = first_line(&long);
        assert_eq!(title.chars().count(), 25);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn first_message_title_only_fills_the_placeholder() {
        let database = Database::in_memory().expect("db");
        let id = seed(&database);
        database
            .agent_conversations()
            .adopt_title_from_first_message(&id, "第一条消息")
            .expect("adopt");
        let conversation = database.agent_conversations().get(&id).unwrap().unwrap();
        assert_eq!(conversation.title, "第一条消息");
        assert_eq!(conversation.title_source, TitleSource::FirstMessage);

        // 已经改过标题后，首条消息截断不能把它盖回去。
        database
            .agent_conversations()
            .rename_title(&id, "手动标题")
            .unwrap();
        database
            .agent_conversations()
            .adopt_title_from_first_message(&id, "另一条消息")
            .unwrap();
        let conversation = database.agent_conversations().get(&id).unwrap().unwrap();
        assert_eq!(conversation.title, "手动标题");
    }

    #[test]
    fn auto_generated_title_does_not_override_manual() {
        let database = Database::in_memory().expect("db");
        let id = seed(&database);
        let renamed = database
            .agent_conversations()
            .rename_title(&id, "手动标题")
            .unwrap()
            .expect("renamed");
        assert_eq!(renamed.title, "手动标题");
        assert_eq!(renamed.title_source, TitleSource::Manual);

        assert!(
            !database
                .agent_conversations()
                .set_generated_title(&id, "自动标题", false)
                .unwrap()
        );
        let conversation = database.agent_conversations().get(&id).unwrap().unwrap();
        assert_eq!(conversation.title, "手动标题");
        assert_eq!(conversation.title_source, TitleSource::Manual);

        // 手动重新生成允许覆盖手动标题。
        assert!(
            database
                .agent_conversations()
                .set_generated_title(&id, "重新生成", true)
                .unwrap()
        );
        let conversation = database.agent_conversations().get(&id).unwrap().unwrap();
        assert_eq!(conversation.title, "重新生成");
        assert_eq!(conversation.title_source, TitleSource::Generated);
    }

    #[test]
    fn renaming_a_missing_conversation_returns_none() {
        let database = Database::in_memory().expect("db");
        assert!(
            database
                .agent_conversations()
                .rename_title("missing", "标题")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn set_model_updates_the_conversation_or_returns_none() {
        let database = Database::in_memory().expect("db");
        let id = seed(&database);
        let updated = database
            .agent_conversations()
            .set_model(&id, "m2")
            .unwrap()
            .expect("updated");
        assert_eq!(updated.model, "m2");
        assert_eq!(
            database
                .agent_conversations()
                .get(&id)
                .unwrap()
                .unwrap()
                .model,
            "m2"
        );
        assert!(
            database
                .agent_conversations()
                .set_model("missing", "m2")
                .unwrap()
                .is_none()
        );
    }
}
