-- 草稿订阅：指定字幕组模式下点追番先搜资源供用户选组，确认后才转为正式订阅；草稿不自动选种、不在界面出现
ALTER TABLE subscription ADD COLUMN draft INTEGER NOT NULL DEFAULT 0;
-- 指定的版本：「清晰度|字幕语言|字幕形式」（未标注的项留空），与 group_name 一起精确限定只下这个版本；为空表示不限定
ALTER TABLE subscription ADD COLUMN pinned_version TEXT;
