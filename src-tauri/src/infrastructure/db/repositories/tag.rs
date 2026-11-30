use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params, params_from_iter};
use uuid::Uuid;

use crate::{
    domain::{Tag, TagRef, TagWithCount},
    infrastructure::db::{Database, DbError, DbResult},
};

const TAG_FIELDS: &str = "id, name, color, created_at";
/// 新建与改名撞名时的同一句提示；界面据「已存在」判断要不要引导去合并。
const TAG_NAME_TAKEN: &str = "这个标签名已存在";
/// `IN (...)` 一次最多绑多少个 id。SQLite 的变量上限远高于此，分批只为语句缓存友好。
const ID_CHUNK: usize = 500;

pub struct TagRepository {
    database: Database,
}

impl TagRepository {
    pub(crate) fn new(database: Database) -> Self {
        Self { database }
    }

    /// 新建标签。撞名不是数据库错误，而是「已存在，选它或改名」这类可操作的提示，
    /// 因此先按 NOCASE 查一遍，文案与 `rename` 同一句开头。
    pub fn create(&self, name: &str, color: Option<&str>) -> DbResult<Tag> {
        let name = name.trim();
        if name.is_empty() {
            return Err(DbError::InvalidData("tag name cannot be empty".into()));
        }
        let id = Uuid::new_v4().to_string();
        self.database.with_connection(|connection| {
            let taken: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM tags WHERE name = ?1 COLLATE NOCASE)",
                [name],
                |row| row.get(0),
            )?;
            if taken {
                return Err(DbError::InvalidData(TAG_NAME_TAKEN.into()));
            }
            // 先查后插在并发下仍可能撞 UNIQUE，同一条路径一并映射成同样的提示。
            if let Err(error) = connection.execute(
                "INSERT INTO tags(id, name, color) VALUES (?1, ?2, ?3)",
                params![id, name, color],
            ) {
                return if is_unique_violation(&error) {
                    Err(DbError::InvalidData(TAG_NAME_TAKEN.into()))
                } else {
                    Err(error.into())
                };
            }
            get_tag(connection, &id)?.ok_or(DbError::NotFound("tag"))
        })
    }

    pub fn get(&self, id: &str) -> DbResult<Option<Tag>> {
        self.database
            .with_connection(|connection| get_tag(connection, id))
    }

    pub fn list(&self) -> DbResult<Vec<Tag>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {TAG_FIELDS} FROM tags ORDER BY name COLLATE NOCASE, id"
            ))?;
            let rows = statement.query_map([], map_tag)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    pub fn delete(&self, id: &str) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            Ok(connection.execute("DELETE FROM tags WHERE id = ?1", [id])? > 0)
        })
    }

    /// 标签导航页的列表：按使用次数降序，同次数按名字排。
    pub fn list_with_counts(&self) -> DbResult<Vec<TagWithCount>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT tags.id, tags.name, COUNT(capture_tags.capture_id)
                 FROM tags LEFT JOIN capture_tags ON capture_tags.tag_id = tags.id
                 GROUP BY tags.id
                 ORDER BY COUNT(capture_tags.capture_id) DESC, tags.name COLLATE NOCASE, tags.id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok(TagWithCount {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    count: row.get(2)?,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    /// 改名。撞名不自动合并：错误文案会经命令层原样展示给用户，引导去合并而不是重试。
    pub fn rename(&self, id: &str, name: &str) -> DbResult<Tag> {
        let name = name.trim();
        if name.is_empty() {
            return Err(DbError::InvalidData("tag name cannot be empty".into()));
        }
        self.database.with_connection(|connection| {
            let taken: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM tags WHERE name = ?1 COLLATE NOCASE AND id <> ?2)",
                params![name, id],
                |row| row.get(0),
            )?;
            if taken {
                return Err(DbError::InvalidData("这个标签名已存在，可合并到它".into()));
            }
            let changed =
                connection.execute("UPDATE tags SET name = ?2 WHERE id = ?1", params![id, name])?;
            if changed == 0 {
                return Err(DbError::NotFound("tag"));
            }
            get_tag(connection, id)?.ok_or(DbError::NotFound("tag"))
        })
    }

    /// 合并：把 `from` 的关联搬到 `into`，再删掉 `from`。
    /// 关联用 `INSERT OR IGNORE`，同一条随手记同时挂了两个标签时不会撞主键。
    pub fn merge(&self, from: &str, into: &str) -> DbResult<()> {
        if from == into {
            return Ok(());
        }
        self.database.with_transaction(|transaction| {
            ensure_tag_exists(transaction, from)?;
            ensure_tag_exists(transaction, into)?;
            transaction.execute(
                "INSERT OR IGNORE INTO capture_tags(capture_id, tag_id)
                 SELECT capture_id, ?2 FROM capture_tags WHERE tag_id = ?1",
                params![from, into],
            )?;
            transaction.execute("DELETE FROM tags WHERE id = ?1", [from])?;
            Ok(())
        })
    }

    /// 一次查回多条的标签，避免列表逐行查询。
    /// 必须在调用方已有的连接上执行：`with_connection` 不可嵌套。
    pub(super) fn load_for_captures(
        connection: &Connection,
        capture_ids: &[String],
    ) -> DbResult<HashMap<String, Vec<TagRef>>> {
        let mut grouped: HashMap<String, Vec<TagRef>> = HashMap::new();
        for chunk in capture_ids.chunks(ID_CHUNK) {
            if chunk.is_empty() {
                continue;
            }
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let mut statement = connection.prepare(&format!(
                "SELECT capture_tags.capture_id, tags.id, tags.name
                 FROM capture_tags JOIN tags ON tags.id = capture_tags.tag_id
                 WHERE capture_tags.capture_id IN ({placeholders})
                 ORDER BY tags.name COLLATE NOCASE, tags.id"
            ))?;
            let rows = statement.query_map(params_from_iter(chunk.iter()), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    TagRef {
                        id: row.get(1)?,
                        name: row.get(2)?,
                    },
                ))
            })?;
            for row in rows {
                let (capture_id, tag) = row?;
                grouped.entry(capture_id).or_default().push(tag);
            }
        }
        Ok(grouped)
    }

    pub fn set_capture_tags(&self, capture_id: &str, tag_ids: &[String]) -> DbResult<()> {
        let unique_tags = tag_ids.iter().collect::<HashSet<_>>();
        self.database.with_transaction(|transaction| {
            ensure_capture_exists(transaction, capture_id)?;
            transaction.execute(
                "DELETE FROM capture_tags WHERE capture_id = ?1",
                [capture_id],
            )?;
            for tag_id in unique_tags {
                transaction.execute(
                    "INSERT INTO capture_tags(capture_id, tag_id) VALUES (?1, ?2)",
                    params![capture_id, tag_id],
                )?;
            }
            Ok(())
        })
    }

    pub fn for_capture(&self, capture_id: &str) -> DbResult<Vec<Tag>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {TAG_FIELDS}
                 FROM tags JOIN capture_tags ON capture_tags.tag_id = tags.id
                 WHERE capture_tags.capture_id = ?1
                 ORDER BY tags.name COLLATE NOCASE, tags.id"
            ))?;
            let rows = statement.query_map([capture_id], map_tag)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }
}

fn is_unique_violation(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(inner, _)
            if inner.code == rusqlite::ErrorCode::ConstraintViolation
    )
}

fn get_tag(connection: &Connection, id: &str) -> DbResult<Option<Tag>> {
    connection
        .query_row(
            &format!("SELECT {TAG_FIELDS} FROM tags WHERE id = ?1"),
            [id],
            map_tag,
        )
        .optional()
        .map_err(Into::into)
}

fn map_tag(row: &Row<'_>) -> rusqlite::Result<Tag> {
    Ok(Tag {
        id: row.get(0)?,
        name: row.get(1)?,
        color: row.get(2)?,
        created_at: row.get(3)?,
    })
}

fn ensure_tag_exists(transaction: &Transaction<'_>, id: &str) -> DbResult<()> {
    let exists: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM tags WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )?;
    if !exists {
        return Err(DbError::NotFound("tag"));
    }
    Ok(())
}

fn ensure_capture_exists(transaction: &Transaction<'_>, id: &str) -> DbResult<()> {
    let exists: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM captures WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )?;
    if !exists {
        return Err(DbError::NotFound("capture"));
    }
    Ok(())
}
