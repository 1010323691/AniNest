-- 等待资源：长时间几乎没有进度的任务让出同时下载名额（移出内核自动队列，后台继续找资源），有速度后回到队列
ALTER TABLE download_task ADD COLUMN parked INTEGER NOT NULL DEFAULT 0;
-- 让出名额判定的计时窗口：已计秒数与窗口开始时的已下载字节（为空表示尚未开始计）
ALTER TABLE download_task ADD COLUMN idle_secs INTEGER NOT NULL DEFAULT 0;
ALTER TABLE download_task ADD COLUMN idle_mark INTEGER;
