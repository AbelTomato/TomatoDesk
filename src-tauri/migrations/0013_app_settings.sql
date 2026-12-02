-- 通用设置表：单键一条 JSON，原子读写。
--
-- 第一个使用者是 `agent.data_scopes`（五个数据域开关）。MCP 子进程只读打开同一个库，
-- 因此不需要再传一个配置文件路径，也不会出现「文件与库路径不一致」。

CREATE TABLE IF NOT EXISTS app_settings (
    key        TEXT PRIMARY KEY NOT NULL,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
