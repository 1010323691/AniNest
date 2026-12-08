-- 追番后用户在弹窗里接受的降级档位（逗号分隔：unknown / zh-Hant / zh-Hans / 2160p / 1080p / 720p），追加在降级顺序末尾
ALTER TABLE subscription ADD COLUMN accepted_downgrade TEXT NOT NULL DEFAULT '';
