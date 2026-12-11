-- 待回收的文件不在原路径，但库中仍要保留可重试的登记。
ALTER TABLE media_file ADD COLUMN trash_pending INTEGER NOT NULL DEFAULT 0;
