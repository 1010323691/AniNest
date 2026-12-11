-- 有些备份在媒体文件重新扫描前导入，暂存按番剧和集号恢复的记录。
CREATE TABLE pending_playback (
    anime_id INTEGER NOT NULL,
    episode INTEGER NOT NULL,
    position REAL NOT NULL,
    duration REAL,
    finished INTEGER NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (anime_id, episode)
);
