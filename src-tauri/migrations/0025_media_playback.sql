-- 删除文件不丢观看记录：有播放记录的文件删除时只标记 deleted（同时 missing），不再删行；
-- 同一集重新入库时把记录接到新文件上（见 Library::register）
ALTER TABLE media_file ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;

-- 按番记住播放器里选的字幕 / 音轨（mpv）：key 为 `a:<番剧 ID>` 或 `t:<未识别番名>`，值为 JSON（见 player::tracks）
CREATE TABLE track_pref (
    series_key TEXT PRIMARY KEY NOT NULL,
    sub        TEXT,
    audio      TEXT,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
