-- 并行换源：下载太慢自动换源时旧任务不立即移除，与新版本（replaced_by）同时下载，先下完的留下
ALTER TABLE download_task ADD COLUMN racing INTEGER NOT NULL DEFAULT 0;
