-- 最近一次派发失败是否为确定性失败（种子地址 4xx、下载到的不是有效种子）：只有这类失败重试用尽才自动换源，
-- 断网等临时故障不换
ALTER TABLE download_task ADD COLUMN dispatch_fatal INTEGER NOT NULL DEFAULT 0;
-- 已有的派发失败按错误信息回填：不是有效种子、种子过大、地址 4xx（429 除外）
UPDATE download_task SET dispatch_fatal = 1
WHERE info_hash IS NULL AND state = 'error'
  AND (error IN ('下载到的不是有效的种子文件', '种子文件过大') OR (error LIKE '请求失败（4%' AND error NOT LIKE '请求失败（429%'));
