-- 朝闻夕拾：每日简报、原始条目、源运行结果与源配置。
--
-- 只增表，不改旧表。日期使用本地日期 `YYYY-MM-DD`，每天一条简报。

CREATE TABLE IF NOT EXISTS digests (
    date        TEXT PRIMARY KEY NOT NULL,
    status      TEXT NOT NULL CHECK (status IN ('running', 'success', 'failed')),
    content_md  TEXT,
    model       TEXT,
    error       TEXT,
    attempt     INTEGER NOT NULL DEFAULT 0,
    started_at  TEXT NOT NULL,
    finished_at TEXT
);

CREATE TABLE IF NOT EXISTS digest_items (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    digest_date  TEXT NOT NULL,
    source_id    TEXT NOT NULL,
    domain       TEXT NOT NULL CHECK (domain IN ('politics', 'tech')),
    layer        TEXT NOT NULL CHECK (layer IN ('core', 'opinion', 'primary', 'supplement')),
    title        TEXT NOT NULL,
    url          TEXT NOT NULL,
    summary      TEXT,
    published_at TEXT,
    heat         TEXT,
    cluster_key  TEXT
);

CREATE INDEX IF NOT EXISTS idx_digest_items_date ON digest_items(digest_date);

CREATE TABLE IF NOT EXISTS digest_source_runs (
    digest_date TEXT NOT NULL,
    source_id   TEXT NOT NULL,
    status      TEXT NOT NULL CHECK (status IN ('ok', 'failed')),
    item_count  INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    error       TEXT,
    PRIMARY KEY (digest_date, source_id)
);

CREATE TABLE IF NOT EXISTS digest_sources (
    id           TEXT PRIMARY KEY NOT NULL,
    name         TEXT NOT NULL,
    domain       TEXT NOT NULL CHECK (domain IN ('politics', 'tech')),
    layer        TEXT NOT NULL CHECK (layer IN ('core', 'opinion', 'primary', 'supplement')),
    adapter      TEXT NOT NULL,
    url          TEXT NOT NULL,
    enabled      INTEGER NOT NULL DEFAULT 1,
    max_items    INTEGER NOT NULL DEFAULT 15,
    weight       INTEGER NOT NULL DEFAULT 1,
    options_json TEXT NOT NULL DEFAULT '{}',
    builtin      INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
