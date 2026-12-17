use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::json;

use crate::{
    domain::{Digest, DigestItem, DigestItemInput, DigestSource, DigestSourceRun, DigestSummary},
    infrastructure::db::{Database, DbError, DbResult},
};

const DIGEST_FIELDS: &str =
    "date, status, content_md, model, error, attempt, started_at, finished_at";

pub struct DigestRepository {
    database: Database,
}

impl DigestRepository {
    pub(crate) fn new(database: Database) -> Self {
        Self { database }
    }

    pub fn list_digests(&self, limit: usize) -> DbResult<Vec<DigestSummary>> {
        let limit = limit.clamp(1, 365) as i64;
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT date, status, error, attempt, started_at, finished_at
                 FROM digests ORDER BY date DESC LIMIT ?1",
            )?;
            let rows = statement.query_map([limit], map_digest_summary)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    pub fn get_digest(&self, date: &str) -> DbResult<Option<Digest>> {
        self.database.with_connection(|connection| {
            connection
                .query_row(
                    &format!("SELECT {DIGEST_FIELDS} FROM digests WHERE date = ?1"),
                    [date],
                    map_digest,
                )
                .optional()
                .map_err(Into::into)
        })
    }

    /// 开始一次生成：把当天记录置为 running 并清空上一次的正文与错误。
    pub fn start_run(&self, date: &str, model: Option<&str>, attempt: i64) -> DbResult<Digest> {
        let started_at = now_iso();
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO digests(date, status, content_md, model, error, attempt, started_at, finished_at)
                 VALUES (?1, 'running', NULL, ?2, NULL, ?3, ?4, NULL)
                 ON CONFLICT(date) DO UPDATE SET
                     status = 'running',
                     content_md = NULL,
                     model = excluded.model,
                     error = NULL,
                     attempt = excluded.attempt,
                     started_at = excluded.started_at,
                     finished_at = NULL",
                params![date, model, attempt, started_at],
            )?;
            get_digest(connection, date)?.ok_or(DbError::NotFound("digest"))
        })
    }

    pub fn finish_success(&self, date: &str, content_md: &str, model: &str) -> DbResult<Digest> {
        let finished_at = now_iso();
        self.database.with_connection(|connection| {
            connection.execute(
                "UPDATE digests
                 SET status = 'success', content_md = ?2, model = ?3, error = NULL, finished_at = ?4
                 WHERE date = ?1",
                params![date, content_md, model, finished_at],
            )?;
            get_digest(connection, date)?.ok_or(DbError::NotFound("digest"))
        })
    }

    pub fn finish_failed(&self, date: &str, error: &str, attempt: i64) -> DbResult<Digest> {
        let finished_at = now_iso();
        self.database.with_connection(|connection| {
            connection.execute(
                "UPDATE digests
                 SET status = 'failed', error = ?2, attempt = ?3, finished_at = ?4
                 WHERE date = ?1",
                params![date, error, attempt, finished_at],
            )?;
            get_digest(connection, date)?.ok_or(DbError::NotFound("digest"))
        })
    }

    /// 上次进程退出时留下的 `running` 记录：启动时收成 `failed`，否则调度器会一直跳过。
    pub fn recover_interrupted(&self) -> DbResult<usize> {
        let finished_at = now_iso();
        self.database.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE digests
                 SET status = 'failed', error = '上次生成被中断', finished_at = ?1
                 WHERE status = 'running'",
                [finished_at],
            )?)
        })
    }

    pub fn latest_success_date(&self) -> DbResult<Option<String>> {
        self.database.with_connection(|connection| {
            connection
                .query_row(
                    "SELECT date FROM digests WHERE status = 'success' ORDER BY date DESC LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .optional()
                .map_err(Into::into)
        })
    }

    /// 用本次抓到的条目替换当天旧条目：重跑后不残留上一次的数据。
    pub fn replace_items(&self, date: &str, items: &[DigestItemInput]) -> DbResult<()> {
        self.database.with_transaction(|transaction| {
            transaction.execute("DELETE FROM digest_items WHERE digest_date = ?1", [date])?;
            let mut statement = transaction.prepare(
                "INSERT INTO digest_items(
                     digest_date, source_id, domain, layer, title, url, summary,
                     published_at, heat, cluster_key
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for item in items {
                statement.execute(params![
                    date,
                    item.source_id,
                    item.domain.as_str(),
                    item.layer.as_str(),
                    item.title,
                    item.url,
                    item.summary,
                    item.published_at,
                    item.heat,
                    item.cluster_key,
                ])?;
            }
            Ok(())
        })
    }

    pub fn list_items(&self, date: &str) -> DbResult<Vec<DigestItem>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT id, digest_date, source_id, domain, layer, title, url, summary,
                        published_at, heat, cluster_key
                 FROM digest_items WHERE digest_date = ?1 ORDER BY id",
            )?;
            let rows = statement.query_map([date], map_item)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    pub fn replace_source_runs(&self, date: &str, runs: &[DigestSourceRun]) -> DbResult<()> {
        self.database.with_transaction(|transaction| {
            transaction.execute(
                "DELETE FROM digest_source_runs WHERE digest_date = ?1",
                [date],
            )?;
            let mut statement = transaction.prepare(
                "INSERT INTO digest_source_runs(digest_date, source_id, status, item_count, duration_ms, error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for run in runs {
                statement.execute(params![
                    date,
                    run.source_id,
                    run.status.as_str(),
                    run.item_count,
                    run.duration_ms,
                    run.error,
                ])?;
            }
            Ok(())
        })
    }

    pub fn list_source_runs(&self, date: &str) -> DbResult<Vec<DigestSourceRun>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT source_id, status, item_count, duration_ms, error
                 FROM digest_source_runs WHERE digest_date = ?1 ORDER BY source_id",
            )?;
            let rows = statement.query_map([date], |row| {
                let status: String = row.get(1)?;
                Ok(DigestSourceRun {
                    source_id: row.get(0)?,
                    status: parse_column(1, &status)?,
                    item_count: row.get(2)?,
                    duration_ms: row.get(3)?,
                    error: row.get(4)?,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    pub fn list_sources(&self) -> DbResult<Vec<DigestSource>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT id, name, domain, layer, adapter, url, enabled, max_items, weight,
                        options_json, builtin
                 FROM digest_sources ORDER BY domain, layer, id",
            )?;
            let rows = statement.query_map([], map_source)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
    }

    pub fn get_source(&self, id: &str) -> DbResult<Option<DigestSource>> {
        self.database.with_connection(|connection| {
            connection
                .query_row(
                    "SELECT id, name, domain, layer, adapter, url, enabled, max_items, weight,
                            options_json, builtin
                     FROM digest_sources WHERE id = ?1",
                    [id],
                    map_source,
                )
                .optional()
                .map_err(Into::into)
        })
    }

    /// 新增或更新一个源。`builtin` 由调用方决定：自定义源一律为 `false`。
    pub fn upsert_source(&self, source: &DigestSource) -> DbResult<DigestSource> {
        let id = source.id.trim();
        if id.is_empty() {
            return Err(DbError::InvalidData(
                "digest source id cannot be empty".into(),
            ));
        }
        let options = serde_json::to_string(&source.options).unwrap_or_else(|_| "{}".into());
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO digest_sources(
                     id, name, domain, layer, adapter, url, enabled, max_items, weight,
                     options_json, builtin
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(id) DO UPDATE SET
                     name = excluded.name,
                     domain = excluded.domain,
                     layer = excluded.layer,
                     adapter = excluded.adapter,
                     url = excluded.url,
                     enabled = excluded.enabled,
                     max_items = excluded.max_items,
                     weight = excluded.weight,
                     options_json = excluded.options_json,
                     updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
                params![
                    id,
                    source.name.trim(),
                    source.domain.as_str(),
                    source.layer.as_str(),
                    source.adapter.trim(),
                    source.url.trim(),
                    i64::from(source.enabled),
                    source.max_items,
                    source.weight,
                    options,
                    i64::from(source.builtin),
                ],
            )?;
            get_source(connection, id)?.ok_or(DbError::NotFound("digest source"))
        })
    }

    pub fn delete_source(&self, id: &str) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            Ok(connection.execute("DELETE FROM digest_sources WHERE id = ?1", [id])? > 0)
        })
    }

    /// 补齐内置源：新库插入默认项；旧库只更新内置元信息，保留用户改过的 `enabled`。
    pub fn ensure_builtin_sources(&self, sources: &[DigestSource]) -> DbResult<()> {
        self.database.with_transaction(|transaction| {
            for source in sources {
                let options =
                    serde_json::to_string(&source.options).unwrap_or_else(|_| "{}".into());
                transaction.execute(
                    "INSERT INTO digest_sources(
                         id, name, domain, layer, adapter, url, enabled, max_items, weight,
                         options_json, builtin
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 1)
                     ON CONFLICT(id) DO UPDATE SET
                         name = excluded.name,
                         domain = excluded.domain,
                         layer = excluded.layer,
                         adapter = excluded.adapter,
                         url = excluded.url,
                         max_items = excluded.max_items,
                         weight = excluded.weight,
                         options_json = excluded.options_json,
                         builtin = 1,
                         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
                    params![
                        source.id,
                        source.name,
                        source.domain.as_str(),
                        source.layer.as_str(),
                        source.adapter,
                        source.url,
                        i64::from(source.enabled),
                        source.max_items,
                        source.weight,
                        options,
                    ],
                )?;
            }
            Ok(())
        })
    }
}

fn get_digest(connection: &Connection, date: &str) -> DbResult<Option<Digest>> {
    connection
        .query_row(
            &format!("SELECT {DIGEST_FIELDS} FROM digests WHERE date = ?1"),
            [date],
            map_digest,
        )
        .optional()
        .map_err(Into::into)
}

/// 把数据库里的枚举字符串还原成领域枚举；非法值当作列转换错误上报。
fn parse_column<T: std::str::FromStr<Err = String>>(
    index: usize,
    raw: &str,
) -> rusqlite::Result<T> {
    raw.parse().map_err(|error: String| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, error)),
        )
    })
}

fn map_digest(row: &Row<'_>) -> rusqlite::Result<Digest> {
    let status: String = row.get(1)?;
    Ok(Digest {
        date: row.get(0)?,
        status: parse_column(1, &status)?,
        content_md: row.get(2)?,
        model: row.get(3)?,
        error: row.get(4)?,
        attempt: row.get(5)?,
        started_at: row.get(6)?,
        finished_at: row.get(7)?,
    })
}

fn map_digest_summary(row: &Row<'_>) -> rusqlite::Result<DigestSummary> {
    let status: String = row.get(1)?;
    Ok(DigestSummary {
        date: row.get(0)?,
        status: parse_column(1, &status)?,
        error: row.get(2)?,
        attempt: row.get(3)?,
        started_at: row.get(4)?,
        finished_at: row.get(5)?,
    })
}

fn map_item(row: &Row<'_>) -> rusqlite::Result<DigestItem> {
    let domain: String = row.get(3)?;
    let layer: String = row.get(4)?;
    Ok(DigestItem {
        id: row.get(0)?,
        digest_date: row.get(1)?,
        item: DigestItemInput {
            source_id: row.get(2)?,
            domain: parse_column(3, &domain)?,
            layer: parse_column(4, &layer)?,
            title: row.get(5)?,
            url: row.get(6)?,
            summary: row.get(7)?,
            published_at: row.get(8)?,
            heat: row.get(9)?,
            cluster_key: row.get(10)?,
        },
    })
}

fn map_source(row: &Row<'_>) -> rusqlite::Result<DigestSource> {
    let domain: String = row.get(2)?;
    let layer: String = row.get(3)?;
    let options_json: String = row.get(9)?;
    Ok(DigestSource {
        id: row.get(0)?,
        name: row.get(1)?,
        domain: parse_column(2, &domain)?,
        layer: parse_column(3, &layer)?,
        adapter: row.get(4)?,
        url: row.get(5)?,
        enabled: row.get::<_, i64>(6)? != 0,
        max_items: row.get(7)?,
        weight: row.get(8)?,
        options: serde_json::from_str(&options_json).unwrap_or_else(|_| json!({})),
        builtin: row.get::<_, i64>(10)? != 0,
    })
}

fn get_source(connection: &Connection, id: &str) -> DbResult<Option<DigestSource>> {
    connection
        .query_row(
            "SELECT id, name, domain, layer, adapter, url, enabled, max_items, weight,
                    options_json, builtin
             FROM digest_sources WHERE id = ?1",
            [id],
            map_source,
        )
        .optional()
        .map_err(Into::into)
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
