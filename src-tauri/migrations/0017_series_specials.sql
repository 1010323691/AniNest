-- 衍生作品（剧场版、OVA 等）归入所属系列的 `Specials`：season = 0。
-- 追溯规则也有变化（可穿过途经的剧场版）：保留已有归属（version 1），后台按新规则重新解析后原地更新，
-- 解析完成前目录不变，避免文件先挪回原处再挪回来。
CREATE TABLE anime_series_new (
    anime_id      INTEGER PRIMARY KEY NOT NULL REFERENCES anime(id) ON DELETE CASCADE,
    root_id       INTEGER NOT NULL,                  -- 系列第一季的 Bangumi 条目 ID
    root_name     TEXT,
    root_name_cn  TEXT,
    root_air_date TEXT,
    season        INTEGER NOT NULL CHECK (season >= 0), -- 0 为衍生作品，放进系列的 Specials
    version       INTEGER NOT NULL DEFAULT 0,        -- 解析规则版本，低于当前版本的会重新解析
    resolved_at   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
INSERT INTO anime_series_new (anime_id, root_id, root_name, root_name_cn, root_air_date, season, version, resolved_at)
    SELECT anime_id, root_id, root_name, root_name_cn, root_air_date, season, 1, resolved_at FROM anime_series;
DROP TABLE anime_series;
ALTER TABLE anime_series_new RENAME TO anime_series;
CREATE INDEX idx_anime_series_root ON anime_series (root_id, season);
