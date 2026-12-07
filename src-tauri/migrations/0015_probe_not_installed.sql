-- 探测状态多一档：not_installed（命令在，但它要拉的东西还没下载）。
--
-- 为什么不能只改 Rust 枚举：0012 给 probe_status 加了 CHECK，写库时新值会被
-- 约束拒掉，探测结果就落不了盘。SQLite 又不能 ALTER 掉 CHECK，只能重建表。
--
-- 重建时列必须写全（0014 已经加过 harness / env_json）：漏一列等于把那次迁移
-- 的成果丢掉。默认值与 0012 + 0014 保持一致，不在这里顺手改语义。

CREATE TABLE agent_providers_v15 (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL DEFAULT 'acp'
        CHECK (kind IN ('acp', 'cli_stdout')),
    label TEXT NOT NULL,
    command TEXT NOT NULL,
    args_json TEXT NOT NULL DEFAULT '[]',
    cwd TEXT NOT NULL,
    endpoint TEXT NOT NULL DEFAULT 'chat'
        CHECK (endpoint IN ('responses', 'chat')),
    mcp_injection TEXT NOT NULL DEFAULT 'acp'
        CHECK (mcp_injection IN ('acp', 'config')),
    readonly INTEGER NOT NULL DEFAULT 1 CHECK (readonly IN (0, 1)),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    -- unknown：没探过；ok：能起能握手；missing：命令找不到；
    -- not_installed：命令在但包还没下载；failed：装了但起不来。
    probe_status TEXT NOT NULL DEFAULT 'unknown'
        CHECK (probe_status IN ('unknown', 'ok', 'missing', 'not_installed', 'failed')),
    last_error TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    harness TEXT NOT NULL DEFAULT 'custom',
    env_json TEXT NOT NULL DEFAULT '[]'
);

INSERT INTO agent_providers_v15 (
    id, kind, label, command, args_json, cwd, endpoint, mcp_injection,
    readonly, enabled, probe_status, last_error, created_at, updated_at,
    harness, env_json
)
SELECT
    id, kind, label, command, args_json, cwd, endpoint, mcp_injection,
    readonly, enabled, probe_status, last_error, created_at, updated_at,
    harness, env_json
FROM agent_providers;

DROP TABLE agent_providers;

ALTER TABLE agent_providers_v15 RENAME TO agent_providers;
