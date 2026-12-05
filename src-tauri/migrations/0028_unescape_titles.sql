-- 有的站点把转义过的 `&amp;` 放进 CDATA，以前入库的标题与字幕组名里留着实体（`LP-Raws&amp;爱恋字幕社`），
-- 同一个组在不同站点成了两个名字。RSS 解析已改为解码，这里把存量数据解一遍；`&amp;` 最后替换，等同单遍解码。
-- 资源的字幕组名、集数等随解析规则版本更新时按新标题重新解析。
UPDATE release
SET title = REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(title, '&lt;', '<'), '&gt;', '>'), '&quot;', '"'), '&#39;', ''''), '&apos;', ''''), '&amp;', '&')
WHERE title LIKE '%&%;%';

UPDATE release
SET group_name = REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(group_name, '&lt;', '<'), '&gt;', '>'), '&quot;', '"'), '&#39;', ''''), '&apos;', ''''), '&amp;', '&')
WHERE group_name LIKE '%&%;%';

-- 用户指定的字幕组须与解码后的组名一致，否则严格过滤会把该组全部挡掉
UPDATE subscription
SET group_name = REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(group_name, '&lt;', '<'), '&gt;', '>'), '&quot;', '"'), '&#39;', ''''), '&apos;', ''''), '&amp;', '&')
WHERE group_name LIKE '%&%;%';

UPDATE download_task
SET title = REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(title, '&lt;', '<'), '&gt;', '>'), '&quot;', '"'), '&#39;', ''''), '&apos;', ''''), '&amp;', '&')
WHERE title LIKE '%&%;%';
