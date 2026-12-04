-- 番剧所属系列：续作与第一季共用一个番剧目录，按季数放进 `Season NN`。
-- 每部番解析一次（沿 Bangumi 唯一的 TV「前传」追溯到第一季）。根是自己时 root_name 为空，目录名取 anime 表。
CREATE TABLE anime_series (
    anime_id      INTEGER PRIMARY KEY NOT NULL REFERENCES anime(id) ON DELETE CASCADE,
    root_id       INTEGER NOT NULL,                  -- 系列第一季的 Bangumi 条目 ID
    root_name     TEXT,
    root_name_cn  TEXT,
    root_air_date TEXT,
    season        INTEGER NOT NULL CHECK (season >= 1),
    resolved_at   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX idx_anime_series_root ON anime_series (root_id, season);
