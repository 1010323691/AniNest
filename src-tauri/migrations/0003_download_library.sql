-- 下载任务、媒体文件与播放进度。
CREATE TABLE download_task (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    release_id      INTEGER UNIQUE REFERENCES release(id) ON DELETE SET NULL,
    subscription_id INTEGER REFERENCES subscription(id) ON DELETE SET NULL,
    anime_id        INTEGER,
    episode         INTEGER,
    title           TEXT NOT NULL,
    torrent_url     TEXT NOT NULL,
    info_hash       TEXT,
    tag             TEXT NOT NULL UNIQUE,              -- 在下载引擎中标识任务
    save_path       TEXT NOT NULL,
    state           TEXT NOT NULL DEFAULT 'queued'
                    CHECK (state IN ('queued', 'downloading', 'paused', 'seeding', 'completed', 'error')),
    progress        REAL NOT NULL DEFAULT 0,
    size            INTEGER,
    downloaded      INTEGER NOT NULL DEFAULT 0,
    dl_speed        INTEGER NOT NULL DEFAULT 0,
    up_speed        INTEGER NOT NULL DEFAULT 0,
    eta             INTEGER,
    error           TEXT,
    attempts        INTEGER NOT NULL DEFAULT 0,
    organized       INTEGER NOT NULL DEFAULT 0,
    created_at      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    completed_at    TEXT
);
CREATE INDEX idx_download_task_state ON download_task (state);
CREATE INDEX idx_download_task_hash ON download_task (info_hash);

CREATE TABLE media_file (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    anime_id  INTEGER REFERENCES anime(id) ON DELETE SET NULL,
    title     TEXT NOT NULL,                           -- 所属番剧名（未匹配时取文件夹名）
    episode   INTEGER,
    path      TEXT NOT NULL UNIQUE,
    size      INTEGER NOT NULL,
    source    TEXT NOT NULL CHECK (source IN ('download', 'import', 'scan')),
    task_id   INTEGER REFERENCES download_task(id) ON DELETE SET NULL,
    missing   INTEGER NOT NULL DEFAULT 0,
    added_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX idx_media_file_anime ON media_file (anime_id, episode);

CREATE TABLE playback_history (
    media_file_id INTEGER PRIMARY KEY NOT NULL REFERENCES media_file(id) ON DELETE CASCADE,
    position      REAL NOT NULL DEFAULT 0,
    duration      REAL,
    finished      INTEGER NOT NULL DEFAULT 0,
    updated_at    TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
