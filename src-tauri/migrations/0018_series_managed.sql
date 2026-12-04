-- 已由系列整理确认过位置的媒体文件：扫描、导入的文件归属靠目录名猜，第一次整理时有季号保护；
-- 程序挪过或已在正确位置的文件归属已确认，之后规则变化（如独立作品拆分）时照常挪动。
ALTER TABLE media_file ADD COLUMN series_managed INTEGER NOT NULL DEFAULT 0;
