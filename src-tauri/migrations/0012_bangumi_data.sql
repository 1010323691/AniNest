-- Bangumi 条目的别名（简繁异写、罗马音等），按行分隔；用来确认关键字搜索到的资源是不是这部番
ALTER TABLE anime ADD COLUMN aliases TEXT NOT NULL DEFAULT '';
-- 完结时刻（Unix 秒，来自 bangumi-data）；未知为 NULL
ALTER TABLE anime ADD COLUMN ended_at INTEGER;
-- 每周放送的周期起点（Unix 秒，来自 bangumi-data）：播出后的几小时内更勤地检查新资源
ALTER TABLE anime ADD COLUMN weekly_at INTEGER;
