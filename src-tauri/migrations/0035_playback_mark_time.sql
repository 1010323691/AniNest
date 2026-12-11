-- 手动标记的时间与最近一次实际播放时间分开保存。
ALTER TABLE playback_history ADD COLUMN marked_at TEXT;
