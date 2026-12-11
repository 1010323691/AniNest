-- 改名日志中的字幕依赖所属视频先迁移成功。
ALTER TABLE media_move ADD COLUMN video_move_id INTEGER;
