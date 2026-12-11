-- 在线追番模式。
-- 下载闸门关闭（在线追番模式、保存位置不可用）时暂停的任务：与用户手动暂停区分，闸门打开后自动继续
ALTER TABLE download_task ADD COLUMN policy_paused INTEGER NOT NULL DEFAULT 0;
-- 在线模式下取消追番后保留的未完成任务：停止传输并解除自动调度归属，只能由用户在下载页显式管理
ALTER TABLE download_task ADD COLUMN detached INTEGER NOT NULL DEFAULT 0;
-- 下载范围是否已确认。旧订阅沿用原有范围语义（视为已确认）；在线模式新增的长番或总集数未知的番为 0，确认前不自动下载
ALTER TABLE subscription ADD COLUMN range_confirmed INTEGER NOT NULL DEFAULT 1;

-- 剧集级观看进度：按番剧与规范剧集键（`ep:12`、`ep:12.5`、`sp:1`）记录，本地文件、在线播放与 mpv 共用。
-- 旧的 playback_history（按媒体文件）保留，读写经统一的读写层同步
CREATE TABLE episode_progress (
    anime_id       INTEGER NOT NULL,
    episode_key    TEXT NOT NULL,
    bgm_episode_id INTEGER,
    position       REAL NOT NULL DEFAULT 0,
    duration       REAL,
    finished       INTEGER NOT NULL DEFAULT 0,
    -- 写入序号：客户端按会话递增，旧的异步写回（序号更小）不覆盖新状态
    seq            INTEGER NOT NULL DEFAULT 0,
    updated_at     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (anime_id, episode_key)
);
