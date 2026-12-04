-- 分割放送的后半段（「第2部分」「第三季 反击篇」等）与前半段放进同一个 `Season NN`，集号接着前半段往下编：
-- 记下这一部在本季里的集号偏移（前半段的集数之和）。
ALTER TABLE anime_series ADD COLUMN episode_offset INTEGER NOT NULL DEFAULT 0 CHECK (episode_offset >= 0);
