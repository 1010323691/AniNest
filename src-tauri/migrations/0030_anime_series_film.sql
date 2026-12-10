-- 剧场版在系列中的编号（按上映顺序，文件名写作 M01）与副标题
ALTER TABLE anime_series ADD COLUMN film_no INTEGER;
ALTER TABLE anime_series ADD COLUMN film_title TEXT;
