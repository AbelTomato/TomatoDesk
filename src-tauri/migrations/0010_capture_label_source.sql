-- 链接标签来源与补全状态：来源只按可信度单向升级，补全状态让「抓不到」在界面上可见。
-- 迁移前由 database.rs 自动备份数据库到 <数据目录>/backup/。

-- 1) 来源与状态：笔记类两条都为空 / skipped，链接类在下面按历史数据回填。
ALTER TABLE captures ADD COLUMN label_source TEXT;
ALTER TABLE captures ADD COLUMN enrich_state TEXT NOT NULL DEFAULT 'skipped';
ALTER TABLE captures ADD COLUMN enrich_attempted_at TEXT;
ALTER TABLE captures ADD COLUMN enrich_failures INTEGER NOT NULL DEFAULT 0;

-- 2) 现有链接的标题都是 URL 推导出来的：标成最低来源，等更高来源覆盖。
--    标题缺失的记录留 pending，让下一次补全或脚本接手。
UPDATE captures
SET label_source = 'url',
    enrich_state = CASE
        WHEN title IS NULL OR trim(title) = '' THEN 'pending'
        ELSE 'resolved'
    END
WHERE kind = 'link';

-- 3) 补全队列按状态取行，链接量不大，用部分索引即可。
CREATE INDEX IF NOT EXISTS captures_link_enrich_state
    ON captures(enrich_state) WHERE kind = 'link';
