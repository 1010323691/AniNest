-- AniNest 初始 Schema：应用设置。
-- 业务实体（Anime、Subscription、DownloadTask 等）随各阶段以独立迁移加入。
CREATE TABLE IF NOT EXISTS app_settings (
    key        TEXT PRIMARY KEY NOT NULL,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
