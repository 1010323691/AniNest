-- 无人做种判断只累计内核在运行、任务真正在传输的时间（秒），启动时清零
ALTER TABLE download_task ADD COLUMN active_secs INTEGER NOT NULL DEFAULT 0;
-- 洗版：旧版本任务在新版本（release id）整理入库后才移除
ALTER TABLE download_task ADD COLUMN replaced_by INTEGER;
-- 媒体库改名日志：先记录再改名，中途中断时下次启动补完，保证播放进度与字幕关联不丢
CREATE TABLE media_move (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    media_file_id INTEGER,
    old_path      TEXT NOT NULL,
    new_path      TEXT NOT NULL
);
