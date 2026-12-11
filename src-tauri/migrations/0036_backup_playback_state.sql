-- 手动清空进度要能与离线版本和旧备份比较，同时保持最近播放时间。
ALTER TABLE playback_history ADD COLUMN reset INTEGER NOT NULL DEFAULT 0;
ALTER TABLE pending_playback ADD COLUMN marked_at TEXT;
ALTER TABLE pending_playback ADD COLUMN reset INTEGER NOT NULL DEFAULT 0;
