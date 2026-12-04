-- 并行换源：下载太慢自动换源时旧任务不立即移除，与新版本（replaced_by）同时下载，先下完的留下
ALTER TABLE download_task ADD COLUMN racing INTEGER NOT NULL DEFAULT 0;
-- 已提交给内核、但超出同时下载数而在内核自动队列中等待（任务状态仍为 downloading）
ALTER TABLE download_task ADD COLUMN engine_queued INTEGER NOT NULL DEFAULT 0;
