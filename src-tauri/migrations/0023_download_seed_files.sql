-- 合集只下载需要的文件：取得元数据后决定一次（files_planned）；已完成的旧任务无需再决定
ALTER TABLE download_task ADD COLUMN files_planned INTEGER NOT NULL DEFAULT 0;
UPDATE download_task SET files_planned = 1 WHERE completed_at IS NOT NULL;
-- 达到分享率或做种时长上限后已停止做种：只停一次，用户之后手动继续做种的不再干预
ALTER TABLE download_task ADD COLUMN seed_stopped INTEGER NOT NULL DEFAULT 0;
