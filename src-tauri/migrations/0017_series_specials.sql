-- 衍生作品（剧场版、OVA 等）归入所属系列的 `Specials`：season = 0。
-- 追溯规则也有变化（可穿过途经的剧场版），全部清空后按新规则重新解析，媒体库启动时随之整理。
DROP TABLE anime_series;
CREATE TABLE anime_series (
    anime_id      INTEGER PRIMARY KEY NOT NULL REFERENCES anime(id) ON DELETE CASCADE,
    root_id       INTEGER NOT NULL,                  -- 系列第一季的 Bangumi 条目 ID
    root_name     TEXT,
    root_name_cn  TEXT,
    root_air_date TEXT,
    season        INTEGER NOT NULL CHECK (season >= 0), -- 0 为衍生作品，放进系列的 Specials
    resolved_at   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX idx_anime_series_root ON anime_series (root_id, season);
