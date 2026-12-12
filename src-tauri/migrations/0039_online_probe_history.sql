-- 每个来源只保留最近一次测量，播放统计与测速独立过期。
CREATE TABLE online_probe_history (
    info_hash TEXT NOT NULL COLLATE NOCASE,
    anime_id INTEGER NOT NULL,
    episode_key TEXT NOT NULL,
    environment TEXT NOT NULL,
    file_index INTEGER NOT NULL,
    measured_at INTEGER NOT NULL,
    rate INTEGER NOT NULL,
    first_ms INTEGER,
    ready INTEGER NOT NULL,
    margin REAL,
    playback_at INTEGER,
    waits INTEGER NOT NULL,
    wait_ms INTEGER NOT NULL,
    played_ms INTEGER NOT NULL,
    PRIMARY KEY (info_hash, anime_id, episode_key, environment, file_index)
);
CREATE INDEX online_probe_expiry ON online_probe_history(measured_at);
