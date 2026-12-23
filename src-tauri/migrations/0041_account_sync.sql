-- 账号同步（ADR 0012）：云端每个追番、每集进度在本机的对照。同步状态本身（账号、位置、开关）存 app_settings
CREATE TABLE cloud_sync_item (
    kind        TEXT NOT NULL,               -- follow | progress
    subject_id  INTEGER NOT NULL,
    episode_key TEXT NOT NULL DEFAULT '',
    rev         INTEGER NOT NULL,            -- 云端版本
    remote      TEXT NOT NULL,               -- 云端最新内容（JSON）；已取消追番为 null
    merged_rev  INTEGER NOT NULL DEFAULT 0,  -- 已合并到本机的云端版本
    base        TEXT,                        -- 上次合并后本机的内容，用来认出本机之后的改动；从没合并过为空
    local_mark  TEXT,                        -- 上次合并时本机进度的写入标记，没变就不必再比
    sent        TEXT,                        -- 已发出、还不知道云端收没收到的提交（JSON）；有了结果就清空
    PRIMARY KEY (kind, subject_id, episode_key)
);

-- 从账号同步来的追番在这台设备上先不自动下载，等用户确认；只属于本机，不同步
ALTER TABLE subscription ADD COLUMN download_hold INTEGER NOT NULL DEFAULT 0;
-- 用户选「只下没看过的」时略过的集（格式同 skipped_episodes）；只属于本机，不同步
ALTER TABLE subscription ADD COLUMN local_skipped TEXT NOT NULL DEFAULT '';
