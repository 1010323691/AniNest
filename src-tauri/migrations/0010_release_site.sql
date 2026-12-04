-- 资源来自哪个站点（多来源合并后用于展示与跨站去重）；自定义 RSS 的资源为空
ALTER TABLE release ADD COLUMN site TEXT;
UPDATE release SET site = 'mikan' WHERE subscription_id IN (SELECT id FROM subscription WHERE custom_feed_url IS NULL);
CREATE INDEX idx_release_sub_hash ON release (subscription_id, info_hash);
