-- 旧版本下载停滞换源会放宽要求（改选未标注字幕、繁体等），把符合偏好的版本换掉；新规则只换符合偏好的版本。
-- 修复遗留数据：还没下完的「降级换源」版本，若这一集有曾经换源选上过的版本（理由以「换源」开头，符合偏好），
-- 改回由自动选集重新挑选：那些版本恢复为候选，降级换源的版本忽略（其未完成任务由下载循环移除）。
-- 已下完的不动（媒体库已有文件）；没有可恢复版本的不动（宁可继续下载也不让这一集落空）；手动选择的不动。
-- 仍留有任务记录的版本（换源前的旧任务、并行中的来源）不算可恢复：重新选中后不会再建任务，这一集会落空。
CREATE TEMP TABLE relaxed_switch AS
SELECT r.id, r.subscription_id, r.episode FROM release r
WHERE r.status = 'selected' AND r.select_reason LIKE '降级换源%' AND r.locked = 0 AND r.is_batch = 0 AND r.episode IS NOT NULL
  AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.release_id = r.id AND t.completed_at IS NOT NULL)
  AND EXISTS (SELECT 1 FROM release x WHERE x.subscription_id = r.subscription_id AND x.episode = r.episode
              AND x.status = 'ignored' AND x.is_batch = 0 AND x.select_reason LIKE '换源%'
              AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.release_id = x.id));

UPDATE release SET status = 'available'
WHERE status = 'ignored' AND is_batch = 0 AND select_reason LIKE '换源%'
  AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.release_id = release.id)
  AND EXISTS (SELECT 1 FROM relaxed_switch f WHERE f.subscription_id = release.subscription_id AND f.episode = release.episode);

UPDATE release SET status = 'ignored' WHERE id IN (SELECT id FROM relaxed_switch);

DROP TABLE relaxed_switch;
