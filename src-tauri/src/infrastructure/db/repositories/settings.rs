use rusqlite::{OptionalExtension, params};

use crate::infrastructure::db::{Database, DbResult};

/// 通用设置仓储：`app_settings` 是单键一条文本，调用方自己决定 JSON 形状。
pub struct SettingRepository {
    database: Database,
}

impl SettingRepository {
    pub(crate) fn new(database: Database) -> Self {
        Self { database }
    }

    pub fn get(&self, key: &str) -> DbResult<Option<String>> {
        self.database.with_connection(|connection| {
            connection
                .query_row(
                    "SELECT value FROM app_settings WHERE key = ?1",
                    [key],
                    |row| row.get::<_, String>(0),
                )
                .optional()
                .map_err(Into::into)
        })
    }

    /// 存在即覆盖；`updated_at` 跟着刷新，方便排查「开关是什么时候改的」。
    pub fn set(&self, key: &str, value: &str) -> DbResult<()> {
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO app_settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET
                     value = excluded.value,
                     updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
                params![key, value],
            )?;
            Ok(())
        })
    }

    pub fn delete(&self, key: &str) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            Ok(connection.execute("DELETE FROM app_settings WHERE key = ?1", [key])? > 0)
        })
    }
}
