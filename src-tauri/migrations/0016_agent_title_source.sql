-- 会话标题来源：区分首条消息截断、模型生成与手动重命名。
--
-- 默认 first_message：旧会话与新建未命名会话都归为自动占位，可被首轮总结覆盖；
-- 手动重命名写入 manual，此后自动总结不会覆盖它。只加一列，不改旧数据。
ALTER TABLE agent_conversations
    ADD COLUMN title_source TEXT NOT NULL DEFAULT 'first_message'
        CHECK (title_source IN ('first_message', 'generated', 'manual'));
