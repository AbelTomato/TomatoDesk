-- Agent 接入：四张表。
-- 只建表、不改旧表，可单独回退；0012 不写任何初始数据（provider 由启动时补齐）。
--
-- 为什么不存渠道与模型：
-- 渠道（上游地址、密钥、协议、优先级）的真源是 TomatoRouter 的配置，
-- 模型是 Router 的产物、从 GET /v1/models 实时拉，抄一份到库里就要维护双向同步。

CREATE TABLE agent_providers (
    id TEXT PRIMARY KEY NOT NULL,
    -- acp：走 ACP over stdio；cli_stdout：整段输出的降级兜底。
    kind TEXT NOT NULL DEFAULT 'acp'
        CHECK (kind IN ('acp', 'cli_stdout')),
    label TEXT NOT NULL,
    command TEXT NOT NULL,
    -- 参数以 JSON 数组存：形态随 harness 变化，不值得为它建列。
    args_json TEXT NOT NULL DEFAULT '[]',
    -- 空沙箱目录；绝不指向仓库。
    cwd TEXT NOT NULL,
    -- 需要 Router 的哪条入口：Codex 走 responses，其余走 chat。
    endpoint TEXT NOT NULL DEFAULT 'chat'
        CHECK (endpoint IN ('responses', 'chat')),
    -- MCP 注入方式：acp 走 session/new，config 写进 harness 自己的配置。
    mcp_injection TEXT NOT NULL DEFAULT 'acp'
        CHECK (mcp_injection IN ('acp', 'config')),
    readonly INTEGER NOT NULL DEFAULT 1 CHECK (readonly IN (0, 1)),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    -- missing 与 failed 必须区分：前者是没装，后者是装了起不来，给用户的动作不同。
    probe_status TEXT NOT NULL DEFAULT 'unknown'
        CHECK (probe_status IN ('unknown', 'ok', 'missing', 'failed')),
    last_error TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE agent_conversations (
    id TEXT PRIMARY KEY NOT NULL,
    -- 弱关联 agent_providers.id，不建外键（与 tasks.origin_id 一致）：
    -- 描述符可以整体替换，历史会话不该因此被级联删掉。
    provider_id TEXT NOT NULL,
    model TEXT NOT NULL DEFAULT '',
    -- harness 侧的会话 id；握手前为空，进程重启后失效，只用于排查。
    acp_session_id TEXT,
    title TEXT NOT NULL DEFAULT '新对话',
    last_message_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX agent_conversations_recent
    ON agent_conversations(last_message_at DESC, id DESC);

CREATE TABLE agent_messages (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL
        REFERENCES agent_conversations(id) ON DELETE CASCADE,
    -- 会话内递增序号：时间戳精度不够区分同一毫秒内的两条消息。
    seq INTEGER NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    content TEXT NOT NULL DEFAULT '',
    -- streaming 只在生成过程中存在；应用被杀会留下它，启动时统一改成 interrupted，
    -- 否则界面上会出现永远转圈的消息。
    status TEXT NOT NULL DEFAULT 'complete'
        CHECK (status IN ('streaming', 'complete', 'interrupted', 'failed')),
    -- harness 给的原始结束原因，例如 end_turn / cancelled。
    stop_reason TEXT,
    -- 失败分类，前端据此选文案；成功时为空。
    error_code TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE UNIQUE INDEX agent_messages_conversation_seq
    ON agent_messages(conversation_id, seq);

CREATE TABLE agent_message_parts (
    id TEXT PRIMARY KEY NOT NULL,
    message_id TEXT NOT NULL
        REFERENCES agent_messages(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL,
    kind TEXT NOT NULL
        CHECK (kind IN ('text', 'reasoning', 'tool_call', 'tool_result', 'notice')),
    -- 原文 JSON：工具调用与结果的结构随 harness 变化，不做强类型投影。
    payload_json TEXT NOT NULL DEFAULT '{}'
);

CREATE UNIQUE INDEX agent_message_parts_message_ordinal
    ON agent_message_parts(message_id, ordinal);
