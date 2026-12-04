-- 整理到媒体库的结果单独记录，避免被下载状态同步覆盖
ALTER TABLE download_task ADD COLUMN organize_error TEXT;
