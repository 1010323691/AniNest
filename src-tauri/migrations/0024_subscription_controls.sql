-- 追番控制：从第 N 集开始追、跳过指定集、包含词「任一」匹配、完结归档
ALTER TABLE subscription ADD COLUMN start_episode INTEGER CHECK (start_episode IS NULL OR start_episode >= 1);
-- 跳过的集，逗号分隔的升序集号（例如「3,7」）
ALTER TABLE subscription ADD COLUMN skipped_episodes TEXT NOT NULL DEFAULT '';
-- 包含词满足任一即可（默认需全部满足）
ALTER TABLE subscription ADD COLUMN include_any INTEGER NOT NULL DEFAULT 0;
-- 归档时刻：归档的订阅同时暂停，不再检查，列表里单独筛选
ALTER TABLE subscription ADD COLUMN archived_at TEXT;
