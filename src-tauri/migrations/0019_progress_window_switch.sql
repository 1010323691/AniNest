-- 下载停滞换源改为按监测周期内的进度增量判断：active_secs 是本周期已下载的时长（排队、暂停不计），
-- watch_progress 是本周期开始时该来源的进度（为空表示尚未开始计）
ALTER TABLE download_task ADD COLUMN watch_progress REAL;
-- 旧的「预计剩余时间」计时作废，从新周期开始
UPDATE download_task SET active_secs = 0;
