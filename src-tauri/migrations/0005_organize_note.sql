-- 整理提示（例如替换了媒体库中同一集的旧文件），不属于错误
ALTER TABLE download_task ADD COLUMN organize_note TEXT;
