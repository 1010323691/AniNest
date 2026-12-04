-- 番剧、订阅、发布资源与 HTTP 缓存。
CREATE TABLE anime (
    id          INTEGER PRIMARY KEY NOT NULL,          -- Bangumi 条目 ID
    name        TEXT NOT NULL,
    name_cn     TEXT NOT NULL DEFAULT '',
    cover       TEXT,
    air_date    TEXT,
    air_weekday INTEGER,
    eps         INTEGER,
    score       REAL,
    platform    TEXT,
    updated_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE subscription (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    anime_id        INTEGER NOT NULL UNIQUE REFERENCES anime(id) ON DELETE CASCADE,
    status          TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'paused')),
    source          TEXT NOT NULL DEFAULT 'mikan',
    feed_url        TEXT,                               -- 已定位的番剧级 RSS
    custom_feed_url TEXT,                               -- 用户自定义 RSS，优先使用
    keyword         TEXT NOT NULL DEFAULT '',
    group_name      TEXT,                               -- 指定字幕组，NULL 为自动
    resolution      TEXT,                               -- NULL 跟随全局设置
    subtitle        TEXT,                               -- NULL 跟随全局设置
    include_words   TEXT NOT NULL DEFAULT '',
    exclude_words   TEXT NOT NULL DEFAULT '',
    created_at      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    last_checked_at TEXT,
    last_error      TEXT
);

CREATE TABLE release (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    subscription_id INTEGER NOT NULL REFERENCES subscription(id) ON DELETE CASCADE,
    guid            TEXT NOT NULL,
    title           TEXT NOT NULL,
    torrent_url     TEXT NOT NULL,
    info_hash       TEXT,
    size            INTEGER,
    published_at    TEXT,
    group_name      TEXT,
    episode         INTEGER,
    resolution      TEXT,
    subtitle        TEXT,
    is_batch        INTEGER NOT NULL DEFAULT 0,
    status          TEXT NOT NULL DEFAULT 'available' CHECK (status IN ('available', 'selected', 'ignored')),
    created_at      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (subscription_id, guid)
);
CREATE INDEX idx_release_sub_episode ON release (subscription_id, episode);

CREATE TABLE http_cache (
    key        TEXT PRIMARY KEY NOT NULL,
    body       TEXT NOT NULL,
    fetched_at INTEGER NOT NULL
);
