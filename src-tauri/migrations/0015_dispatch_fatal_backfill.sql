-- 0014 的回填误用 info_hash 判断「未进过内核」：入队时 info_hash 可能已从资源带上，导致漏填。
-- 改按 dispatched_at（派发成功才写入）重新回填
UPDATE download_task SET dispatch_fatal = 1
WHERE dispatched_at IS NULL AND state = 'error'
  AND (error IN ('下载到的不是有效的种子文件', '种子文件过大') OR (error LIKE '请求失败（4%' AND error NOT LIKE '请求失败（429%'));
