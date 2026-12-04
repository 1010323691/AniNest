-- 缺发布日期的资源以首次入库时间代替，等待窗口与洗版时限才能到期
UPDATE release SET published_at = replace(created_at, ' ', 'T') || '+00:00' WHERE published_at IS NULL;
