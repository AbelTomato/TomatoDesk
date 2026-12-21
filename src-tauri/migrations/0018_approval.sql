-- 审批中心：Agent 写入的统一审批单与审计留痕。
--
-- 只增表，不改旧表。审批单独立于会话保存：会话删除后记录仍保留，作为审计依据。

CREATE TABLE IF NOT EXISTS approval_requests (
    id              TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL,
    session_id      TEXT,
    source          TEXT NOT NULL CHECK (source IN ('mcp_tool')),
    tool_name       TEXT NOT NULL,
    title           TEXT NOT NULL,
    arguments_json  TEXT NOT NULL DEFAULT '{}',
    side_effect     TEXT NOT NULL CHECK (side_effect IN ('read', 'write', 'high')),
    status          TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'rejected', 'expired')),
    created_at      TEXT NOT NULL,
    resolved_at     TEXT,
    expires_at      TEXT NOT NULL,
    result_json     TEXT
);

CREATE INDEX IF NOT EXISTS idx_approval_requests_status ON approval_requests(status);
CREATE INDEX IF NOT EXISTS idx_approval_requests_conversation
    ON approval_requests(conversation_id, created_at);
