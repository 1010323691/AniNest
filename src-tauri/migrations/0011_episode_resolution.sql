-- 保留旧偏移作为续作提示。新版自动偏移未知时使用 NULL。
ALTER TABLE subscription RENAME COLUMN auto_offset TO legacy_auto_offset;
ALTER TABLE subscription ADD COLUMN auto_offset INTEGER;
ALTER TABLE subscription ADD COLUMN offset_source TEXT CHECK (offset_source IN ('direct', 'chain'));
ALTER TABLE subscription ADD COLUMN offset_unresolved INTEGER NOT NULL DEFAULT 0;
ALTER TABLE release ADD COLUMN alternate_episode INTEGER;
ALTER TABLE release ADD COLUMN alternate_ep_to INTEGER;
ALTER TABLE release ADD COLUMN episode_confirmed INTEGER NOT NULL DEFAULT 0;
-- 升级时暂停派发旧选择，待新版解析器复核标题。
ALTER TABLE release ADD COLUMN episode_pending INTEGER NOT NULL DEFAULT 0;
UPDATE release SET episode_pending = 1;
