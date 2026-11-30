use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter, types::Value};
use uuid::Uuid;

use crate::{
    domain::{
        Capture, CaptureBody, CaptureCounts, CaptureCursor, CaptureKind, CapturePage,
        CapturePageQuery, CaptureSort, CaptureSummary, EnrichState, LabelSource, NewCapture,
    },
    infrastructure::{
        db::{Database, DbError, DbResult},
        link_label::LinkLabels,
    },
};

use super::parse_value;

type RawCapture = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    Option<String>,
    i64,
    String,
    String,
);

type RawSummary = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    String,
    String,
);

const CAPTURE_FIELDS: &str =
    "id, kind, source, url, title, summary, note, body, repo_id, archived_at,
     label_source, enrich_state, enrich_attempted_at, enrich_failures, created_at, updated_at";
const SUMMARY_FIELDS: &str = "id, kind, source, url, title, summary, note, repo_id, archived_at,
     label_source, enrich_state, created_at, updated_at";
const SEARCH_SUMMARY_FIELDS: &str = "captures.id, captures.kind, captures.source, captures.url,
                                     captures.title, captures.summary, captures.note,
                                     captures.repo_id, captures.archived_at,
                                     captures.label_source, captures.enrich_state,
                                     captures.created_at, captures.updated_at";
const SEARCH_LIMIT: u32 = 100;
/// 批量写操作的 id 分块：一条 SQL 最多带这么多占位符。
const BATCH_ID_CHUNK: usize = 200;

/// `label_source` 的可信度排序，必须与 `LabelSource` 的声明顺序一致。
/// 未知取值（含 `manual`）落到 99，任何升级都覆盖不了。
const SOURCE_RANK_SQL: &str = "CASE label_source
        WHEN 'url' THEN 0
        WHEN 'clipboard' THEN 1
        WHEN 'http_meta' THEN 2
        WHEN 'site_api' THEN 3
        WHEN 'webview' THEN 4
        ELSE 99
    END";

pub struct CaptureRepository {
    database: Database,
}

impl CaptureRepository {
    pub(crate) fn new(database: Database) -> Self {
        Self { database }
    }

    pub fn create(&self, capture: NewCapture) -> DbResult<Capture> {
        if capture.source.trim().is_empty() {
            return Err(DbError::InvalidData(
                "capture source cannot be empty".into(),
            ));
        }
        let id = Uuid::new_v4().to_string();
        self.database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO captures(id, kind, source, url, title, summary, note, body, repo_id,
                                      label_source, enrich_state)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    capture.kind.as_str(),
                    capture.source,
                    capture.url,
                    capture.title,
                    capture.summary,
                    capture.note,
                    capture.body,
                    capture.repo_id,
                    capture.label_source.map(LabelSource::as_str),
                    capture.enrich_state.as_str()
                ],
            )?;
            get_capture(connection, &id)?.ok_or(DbError::NotFound("capture"))
        })
    }

    pub fn get(&self, id: &str) -> DbResult<Option<Capture>> {
        self.database
            .with_connection(|connection| get_capture(connection, id))
    }

    pub fn list(&self) -> DbResult<Vec<Capture>> {
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {CAPTURE_FIELDS} FROM captures ORDER BY updated_at DESC, id DESC"
            ))?;
            let rows = statement.query_map([], raw_capture)?;
            rows.map(|row| decode_capture(row?)).collect()
        })
    }

    /// 审计用：所有带链接的记录，不看来源、不看补全状态。
    ///
    /// 不能复用候选集查询——那个按来源过滤，而污染记录的来源恰好是 `webview`，
    /// 正是需要被查出来的那批。
    pub fn list_link_captures(&self) -> DbResult<Vec<Capture>> {
        let sql = format!(
            "SELECT {CAPTURE_FIELDS} FROM captures
             WHERE kind = 'link' AND url IS NOT NULL
             ORDER BY created_at ASC, id ASC"
        );
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(&sql)?;
            let rows = statement.query_map([], raw_capture)?;
            rows.map(|row| decode_capture(row?)).collect()
        })
    }

    /// 键集分页：一次多取一行用于判断是否还有下一页，避免额外的 count 查询。
    pub fn page(&self, query: &CapturePageQuery) -> DbResult<CapturePage> {
        let limit = query.limit.clamp(1, 200);
        let column = query.sort.column();
        let mut sql = format!("SELECT {SUMMARY_FIELDS} FROM captures WHERE 1 = 1");
        let mut values: Vec<Value> = Vec::new();

        match query.archived {
            Some(true) => sql.push_str(" AND archived_at IS NOT NULL"),
            Some(false) => sql.push_str(" AND archived_at IS NULL"),
            None => {}
        }
        if let Some(kind) = query.kind {
            sql.push_str(" AND kind = ?");
            values.push(Value::Text(kind.as_str().to_owned()));
        }
        if let Some(repo_id) = &query.repo_id {
            sql.push_str(" AND repo_id = ?");
            values.push(Value::Text(repo_id.clone()));
        }
        // 多标签取交集：逐条 EXISTS 叠加，键集分页的单行比较保持不变。
        // 用 GROUP BY + HAVING COUNT 会迫使分页再包一层子查询，条件还得写两遍。
        for tag_id in &query.tag_ids {
            sql.push_str(
                " AND EXISTS (SELECT 1 FROM capture_tags
                               WHERE capture_tags.capture_id = captures.id
                                 AND capture_tags.tag_id = ?)",
            );
            values.push(Value::Text(tag_id.clone()));
        }
        if let Some(cursor) = &query.cursor {
            sql.push_str(&format!(" AND ({column} < ? OR ({column} = ? AND id < ?))"));
            values.push(Value::Text(cursor.value.clone()));
            values.push(Value::Text(cursor.value.clone()));
            values.push(Value::Text(cursor.id.clone()));
        }
        sql.push_str(&format!(" ORDER BY {column} DESC, id DESC LIMIT ?"));
        values.push(Value::Integer(i64::from(limit) + 1));

        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(&sql)?;
            let rows = statement.query_map(params_from_iter(values.iter()), raw_summary)?;
            let mut captures = rows
                .map(|row| decode_summary(row?))
                .collect::<DbResult<Vec<_>>>()?;

            let has_more = captures.len() > limit as usize;
            if has_more {
                captures.truncate(limit as usize);
            }
            // 标签在同一连接上批量回填，避免列表逐行查询。
            let ids = captures
                .iter()
                .map(|capture| capture.id.clone())
                .collect::<Vec<_>>();
            let mut tags = super::tag::TagRepository::load_for_captures(connection, &ids)?;
            for capture in &mut captures {
                if let Some(found) = tags.remove(&capture.id) {
                    capture.tags = found;
                }
            }
            let next_cursor = if has_more {
                captures.last().map(|capture| {
                    let value = match query.sort {
                        CaptureSort::Updated => capture.updated_at.clone(),
                        CaptureSort::Created => capture.created_at.clone(),
                    };
                    CaptureCursor {
                        value,
                        id: capture.id.clone(),
                    }
                    .encode()
                })
            } else {
                None
            };

            Ok(CapturePage {
                captures,
                next_cursor,
                has_more,
            })
        })
    }

    /// 归档计数下沉 SQL，避免前端为拿角标而加载全部行。
    pub fn counts(&self, kind: Option<CaptureKind>) -> DbResult<CaptureCounts> {
        self.database.with_connection(|connection| {
            let mut sql = String::from(
                "SELECT COUNT(*),
                        COALESCE(SUM(CASE WHEN archived_at IS NULL THEN 1 ELSE 0 END), 0)
                 FROM captures",
            );
            let values: Vec<Value> = match kind {
                Some(kind) => {
                    sql.push_str(" WHERE kind = ?");
                    vec![Value::Text(kind.as_str().to_owned())]
                }
                None => Vec::new(),
            };

            let mut statement = connection.prepare(&sql)?;
            let (all, active) = statement.query_row(params_from_iter(values.iter()), |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })?;
            Ok(CaptureCounts {
                all,
                active,
                archived: all - active,
            })
        })
    }

    pub fn update(&self, capture: &Capture) -> DbResult<bool> {
        if capture.source.trim().is_empty() {
            return Err(DbError::InvalidData(
                "capture source cannot be empty".into(),
            ));
        }
        // 归档走 set_archived；用户编辑的正文与标签一并通过整行更新保存。
        self.database.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE captures
                 SET kind = ?2, source = ?3, url = ?4, title = ?5, summary = ?6,
                     note = ?7, body = ?8, label_source = ?9, enrich_state = ?10,
                     updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                 WHERE id = ?1",
                params![
                    capture.id,
                    capture.kind.as_str(),
                    capture.source,
                    capture.url,
                    capture.title,
                    capture.summary,
                    capture.note,
                    capture.body,
                    capture.label_source.map(LabelSource::as_str),
                    capture.enrich_state.as_str()
                ],
            )?;
            Ok(changed > 0)
        })
    }

    /// 按来源升级链接标签：只有新来源严格高于现有来源才写，`manual` 永不覆盖。
    ///
    /// 只写 `title` / `summary` / `label_source`，**不碰 `url`**：地址是用户存下来的东西，
    /// 也是这条记录的标识。补全看到的是站点重定向后的落地页（登录页、站点首页），
    /// 拿它覆盖原地址会把记录改得不可恢复；要跟随重定向得另开一个受控方法。
    ///
    /// `allow_same` 让回填脚本能重写同一层的记录（例如把 `--source url --force`
    /// 应用到已标成 `url` 的历史数据）。不更新 `updated_at`，避免补全把旧记录顶到列表顶部。
    pub fn upgrade_link_labels(
        &self,
        id: &str,
        labels: &LinkLabels,
        source: LabelSource,
        allow_same: bool,
    ) -> DbResult<bool> {
        let rank = source.rank();
        let sql = format!(
            "UPDATE captures SET title = ?2, summary = ?3, label_source = ?4
             WHERE id = ?1 AND kind = 'link'
               AND (label_source IS NULL
                    OR ({SOURCE_RANK_SQL}) < ?5
                    OR (?6 = 1 AND ({SOURCE_RANK_SQL}) = ?5))"
        );
        self.database.with_connection(|connection| {
            let changed = connection.execute(
                &sql,
                params![
                    id,
                    labels.title,
                    labels.summary,
                    source.as_str(),
                    rank,
                    allow_same
                ],
            )?;
            Ok(changed > 0)
        })
    }

    /// 只补空着的一侧，不改变来源标记：标签仍来自原来的层级。
    ///
    /// 判断写在 `WHERE` 里而不是先读后写：读到写之间即使被应用补全或用户编辑，
    /// 这一条也不会被覆盖，`updated_at` 不变也就不会把旧记录顶到列表顶部。
    pub fn fill_missing_link_labels(&self, id: &str, labels: &LinkLabels) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE captures
                 SET title = CASE WHEN title IS NULL OR trim(title) = '' THEN ?2 ELSE title END,
                     summary = CASE WHEN summary IS NULL OR trim(summary) = '' THEN ?3 ELSE summary END
                 WHERE id = ?1 AND kind = 'link' AND url IS NOT NULL
                   AND (title IS NULL OR trim(title) = '' OR summary IS NULL OR trim(summary) = '')",
                params![id, labels.title, labels.summary],
            )?;
            Ok(changed > 0)
        })
    }

    /// 记录一次补全结果：同时更新状态、尝试时间与连续失败次数。
    ///
    /// 只有 `failed` 累加计数；`resolved` 与 `need_login` 说明网络这一层已经通了，
    /// 清零可以让后续按站点退避不被登录墙拖累。
    /// 不改 `updated_at`：补全属于后台维护，不该影响列表排序。
    pub fn set_enrich_state(&self, id: &str, state: EnrichState) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE captures
                 SET enrich_state = ?2,
                     enrich_attempted_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
                     enrich_failures = CASE
                         WHEN ?2 = 'failed' THEN enrich_failures + 1
                         WHEN ?2 IN ('resolved', 'need_login') THEN 0
                         ELSE enrich_failures
                     END
                 WHERE id = ?1",
                params![id, state.as_str()],
            )?;
            Ok(changed > 0)
        })
    }

    /// 回填脚本的候选集：标签缺失、来源更低，或 `allow_same` 时同层的记录。
    ///
    /// `manual` 永远排除；按创建时间从旧到新处理，`limit` 为空表示不限量。
    pub fn list_link_label_candidates(
        &self,
        source: LabelSource,
        allow_same: bool,
        limit: Option<usize>,
    ) -> DbResult<Vec<Capture>> {
        let limit = limit.map_or(-1, |limit| i64::try_from(limit).unwrap_or(i64::MAX));
        let sql = format!(
            "SELECT {CAPTURE_FIELDS} FROM captures
             WHERE kind = 'link' AND url IS NOT NULL
               AND (label_source IS NULL OR label_source <> 'manual')
               AND (title IS NULL OR trim(title) = ''
                    OR summary IS NULL OR trim(summary) = ''
                    OR ({SOURCE_RANK_SQL}) < ?1
                    OR (?2 = 1 AND ({SOURCE_RANK_SQL}) = ?1))
             ORDER BY created_at ASC, id ASC
             LIMIT ?3"
        );
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(&sql)?;
            let rows =
                statement.query_map(params![source.rank(), allow_same, limit], raw_capture)?;
            rows.map(|row| decode_capture(row?)).collect()
        })
    }

    /// 归档 / 取消归档。重复归档保留第一次的归档时间。
    pub fn set_archived(&self, id: &str, archived: bool) -> DbResult<bool> {
        Ok(self.set_archived_many(&[id.to_owned()], archived)? > 0)
    }

    /// 在一个事务内批量归档或恢复，SQL 按 200 个 id 分块。
    pub fn set_archived_many(&self, ids: &[String], archived: bool) -> DbResult<usize> {
        let unique_ids = unique_ids(ids);
        if unique_ids.is_empty() {
            return Ok(0);
        }

        self.database.with_transaction(|transaction| {
            let mut affected = 0;
            for chunk in unique_ids.chunks(BATCH_ID_CHUNK) {
                let placeholders = (1..=chunk.len())
                    .map(|index| format!("?{index}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let archived_param = chunk.len() + 1;
                let sql = format!(
                    "UPDATE captures
                     SET archived_at = CASE
                             WHEN ?{archived_param} = 1 THEN COALESCE(archived_at, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
                             ELSE NULL
                         END,
                         updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                     WHERE id IN ({placeholders})"
                );
                let mut values = chunk
                    .iter()
                    .cloned()
                    .map(Value::Text)
                    .collect::<Vec<_>>();
                values.push(Value::Integer(if archived { 1 } else { 0 }));
                affected += transaction.execute(&sql, params_from_iter(values.iter()))?;
            }
            Ok(affected)
        })
    }

    pub fn delete(&self, id: &str) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            Ok(connection.execute("DELETE FROM captures WHERE id = ?1", [id])? > 0)
        })
    }

    /// 硬删除：不可逆，只返回真正删掉的行数。
    ///
    /// `capture_tags` 由外键 CASCADE 清理，FTS 由 `captures_fts_delete` 触发器同步；
    /// 缺失的 id 不算失败——另一端已经删掉的行不该让整批操作报错。
    /// 与归档共用 200 一批的事务写法，避免一次拼出过长的 `IN` 列表。
    pub fn delete_many(&self, ids: &[String]) -> DbResult<usize> {
        let unique_ids = unique_ids(ids);
        if unique_ids.is_empty() {
            return Ok(0);
        }

        self.database.with_transaction(|transaction| {
            let mut affected = 0;
            for chunk in unique_ids.chunks(BATCH_ID_CHUNK) {
                let placeholders = (1..=chunk.len())
                    .map(|index| format!("?{index}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!("DELETE FROM captures WHERE id IN ({placeholders})");
                affected += transaction.execute(&sql, params_from_iter(chunk.iter()))?;
            }
            Ok(affected)
        })
    }

    pub fn search(&self, query: &str) -> DbResult<Vec<CaptureSummary>> {
        let query = fts_query(query);
        if query.is_empty() {
            return Ok(Vec::new());
        }
        self.database.with_connection(|connection| {
            let mut statement = connection.prepare(&format!(
                "SELECT {SEARCH_SUMMARY_FIELDS} FROM captures_fts
                 JOIN captures ON captures.rowid = captures_fts.rowid
                 WHERE captures_fts MATCH ?1
                 ORDER BY rank, captures.updated_at DESC
                 LIMIT ?2"
            ))?;
            let rows = statement.query_map(params![query, SEARCH_LIMIT], raw_summary)?;
            let mut captures = rows
                .map(|row| decode_summary(row?))
                .collect::<DbResult<Vec<_>>>()?;
            // 与 `page` 同一套回填：搜索结果也是 CaptureSummary，标签不能恒为空。
            // 必须复用当前连接，`with_connection` 嵌套会等锁。
            let ids = captures
                .iter()
                .map(|capture| capture.id.clone())
                .collect::<Vec<_>>();
            let mut tags = super::tag::TagRepository::load_for_captures(connection, &ids)?;
            for capture in &mut captures {
                if let Some(found) = tags.remove(&capture.id) {
                    capture.tags = found;
                }
            }
            Ok(captures)
        })
    }

    pub fn get_body(&self, id: &str) -> DbResult<Option<CaptureBody>> {
        self.database.with_connection(|connection| {
            let result = connection
                .query_row(
                    "SELECT id, kind, url, body FROM captures WHERE id = ?1",
                    [id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, Option<String>>(3)?,
                        ))
                    },
                )
                .optional()?;
            result
                .map(|row| {
                    Ok(CaptureBody {
                        id: row.0,
                        kind: parse_value(row.1, "capture kind")?,
                        url: row.2,
                        body: row.3,
                    })
                })
                .transpose()
        })
    }

    /// 回源抓到的正文写回本地，下一次直接命中缓存。
    pub fn set_body(&self, id: &str, body: &str) -> DbResult<bool> {
        self.database.with_connection(|connection| {
            Ok(connection.execute(
                "UPDATE captures SET body = ?2 WHERE id = ?1",
                params![id, body],
            )? > 0)
        })
    }
}

/// 批量 id 去重并保持顺序：重复的 id 会让 `affected` 与前端预期对不上。
fn unique_ids(ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::with_capacity(ids.len());
    ids.iter()
        .filter(|id| seen.insert(id.as_str()))
        .cloned()
        .collect()
}

fn get_capture(connection: &Connection, id: &str) -> DbResult<Option<Capture>> {
    let result = connection
        .query_row(
            &format!("SELECT {CAPTURE_FIELDS} FROM captures WHERE id = ?1"),
            [id],
            raw_capture,
        )
        .optional()?;
    result.map(decode_capture).transpose()
}

fn raw_capture(row: &Row<'_>) -> rusqlite::Result<RawCapture> {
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

fn raw_summary(row: &Row<'_>) -> rusqlite::Result<RawSummary> {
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

fn decode_capture(row: RawCapture) -> DbResult<Capture> {
    Ok(Capture {
        id: row.0,
        kind: parse_value(row.1, "capture kind")?,
        source: row.2,
        url: row.3,
        title: row.4,
        summary: row.5,
        note: row.6,
        body: row.7,
        repo_id: row.8,
        archived_at: row.9,
        label_source: row
            .10
            .map(|value| parse_value(value, "label source"))
            .transpose()?,
        enrich_state: parse_value(row.11, "enrich state")?,
        enrich_attempted_at: row.12,
        enrich_failures: row.13,
        created_at: row.14,
        updated_at: row.15,
    })
}

fn decode_summary(row: RawSummary) -> DbResult<CaptureSummary> {
    Ok(CaptureSummary {
        id: row.0,
        kind: parse_value(row.1, "capture kind")?,
        source: row.2,
        url: row.3,
        title: row.4,
        summary: row.5,
        note: row.6,
        repo_id: row.7,
        archived_at: row.8,
        label_source: row
            .9
            .map(|value| parse_value(value, "label source"))
            .transpose()?,
        enrich_state: parse_value(row.10, "enrich state")?,
        // 标签由 `page` / `search` 在同一个连接上批量回填，单行解码时留空。
        tags: Vec::new(),
        created_at: row.11,
        updated_at: row.12,
    })
}

fn fts_query(query: &str) -> String {
    query
        .split_whitespace()
        .map(|word| format!("\"{}\"", word.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}
