-- 弹幕（ADR 0011）。
-- 远端弹幕缓存：弹弹play的条目映射与整集弹幕原始 JSON，键带前缀（`map:`、`ep:`）。
-- 只是缓存，按最后一次观看时间清理，不随导出备份
CREATE TABLE danmaku_cache (
    key        TEXT PRIMARY KEY NOT NULL,
    body       TEXT NOT NULL,
    fetched_at INTEGER NOT NULL,
    viewed_at  INTEGER NOT NULL
);
CREATE INDEX danmaku_cache_viewed ON danmaku_cache(viewed_at);

-- 用户自己发的弹幕：只存本地，与远端弹幕一起显示；属于用户数据，从不自动清理，随导出备份。
-- 剧集键与 episode_progress 一致（`ep:12`、`ep:12.5`、`sp:1`）
CREATE TABLE danmaku_local (
    id          INTEGER PRIMARY KEY NOT NULL,
    anime_id    INTEGER NOT NULL,
    episode_key TEXT NOT NULL,
    time        REAL NOT NULL,
    mode        INTEGER NOT NULL DEFAULT 1,
    color       INTEGER NOT NULL DEFAULT 16777215,
    text        TEXT NOT NULL,
    created_at  INTEGER NOT NULL
);
-- 导入时据此去重
CREATE UNIQUE INDEX danmaku_local_identity ON danmaku_local(anime_id, episode_key, time, text, created_at);
