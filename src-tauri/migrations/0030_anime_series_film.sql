-- 剧场版正片自己的目录名「<片名> (<年份>)」：放在与 TV 同级的「<剧名> 剧场版」目录下
ALTER TABLE anime_series ADD COLUMN film_title TEXT;
