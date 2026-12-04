-- 片头片尾时间缓存（AniSkip，见 ADR 0007）：按 MAL 条目、集号与片源时长（秒）缓存；body 为空表示查不到
CREATE TABLE skip_time (
    mal_id     INTEGER NOT NULL,
    episode    INTEGER NOT NULL,
    length_sec INTEGER NOT NULL,
    body       TEXT,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (mal_id, episode, length_sec)
);
