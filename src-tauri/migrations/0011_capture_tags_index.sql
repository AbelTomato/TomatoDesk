-- 按标签反查随手记：筛选带与标签页计数都从这里走。
-- 主键 (capture_id, tag_id) 只覆盖「某条随手记有哪些标签」，反方向会全表扫。
CREATE INDEX IF NOT EXISTS capture_tags_tag ON capture_tags(tag_id);
