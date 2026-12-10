//! 番剧在媒体库中的归属：续作与第一季共用一个番剧目录（以第一季的名称与开播年份命名），
//! 按在系列中的季数放进 `Season NN`；分割放送的几部分（「第2部分」「第三季 反击篇」）同在一季，集号接着往下编：
//!
//! ```text
//! <媒体库>/进击的巨人 (2013)/Season 01/进击的巨人 - S01E01.mkv
//! <媒体库>/进击的巨人 (2013)/Season 02/进击的巨人 - S02E01.mkv
//! ```
//!
//! 归属由 [`Bangumi::series_root`] 解析一次后记在 `anime_series`；还没解析（如断网）时暂按独立番剧
//! 放在自己的目录，下次启动解析成功后由 [`super::service::Library::migrate_layout`] 挪到系列目录。

use std::path::{Path, PathBuf};

use sqlx::SqlitePool;

use super::fsutil::{episode_path, film_path, show_dir, special_path};
use crate::core::AppResult;
use crate::providers::bangumi::Bangumi;
use crate::subscription::matching::{normalize, season_number, strip_season};

/// 系列目录名：去掉季数标记后的番名（去掉后为空时保留原名）
pub fn series_title(title: &str) -> String {
    let stripped = strip_season(title);
    if stripped.trim().is_empty() { title.trim().to_owned() } else { stripped }
}

/// 与 `anime a` 一起查询时取目录信息：`LEFT JOIN anime_series sr ON sr.anime_id = a.id`。
/// 根是自己或尚未解析时用本番的名称与年份；季数未解析时为空（由调用方决定默认值），集号偏移未解析时为 0。
pub const FOLDER_COLUMNS: &str = "COALESCE(NULLIF(sr.root_name_cn, ''), NULLIF(sr.root_name, ''), NULLIF(a.name_cn, ''), a.name) AS folder_title,
    substr(CASE WHEN sr.root_name IS NULL THEN a.air_date ELSE sr.root_air_date END, 1, 4) AS folder_year, sr.season AS folder_season,
    COALESCE(sr.episode_offset, 0) AS folder_offset, sr.film_no AS folder_film_no, sr.film_title AS folder_film_title";

/// [`FOLDER_COLUMNS`] 查出的一行：目录名、年份、季数、集号偏移、剧场版编号与副标题
type FolderRow = (String, Option<String>, Option<i64>, i64, Option<i64>, Option<String>);

/// 剧场版在系列里的位置
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Film {
    /// 按上映顺序的编号（文件名里的 M01）
    pub number: u32,
    pub subtitle: Option<String>,
}

/// 一部番在媒体库中的位置
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// 番剧目录名（系列第一季的名称）
    pub title: String,
    pub year: Option<i32>,
    pub season: u32,
    /// 在这一季里的集号偏移：分割放送的后半段接着前半段编号（本部第 1 集是这一季的第 offset + 1 集）
    pub offset: u32,
    /// 剧场版：正片按编号与副标题命名（`M01 - 副标题`）
    pub film: Option<Film>,
}

impl Folder {
    /// 目录名不带季数（「第二季」「Season 2」等）：季数只体现在 `Season NN`。
    /// 已解析的季数 0 表示衍生作品（放进 `Specials`）；尚未解析系列时，季数取番名里的季数标记，没有则为第 1 季。
    pub fn from_row(title: String, year: Option<&str>, season: Option<i64>, offset: i64) -> Self {
        let marked = season_number(&title);
        Self {
            title: series_title(&title),
            year: year.and_then(|y| y.parse().ok()),
            season: season.and_then(|s| u32::try_from(s).ok()).or(marked).unwrap_or(1),
            offset: u32::try_from(offset).unwrap_or(0),
            film: None,
        }
    }

    /// 带上剧场版编号（只对衍生作品有效：放在 Specials 里的才按剧场版命名）
    pub fn with_film(mut self, number: Option<i64>, subtitle: Option<String>) -> Self {
        self.film = number
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0 && self.is_specials())
            .map(|number| Film { number, subtitle });
        self
    }

    /// 剧场版正片的位置；不是剧场版时为 None
    pub fn film_path(&self, library: &Path, ext: &str) -> Option<PathBuf> {
        let film = self.film.as_ref()?;
        // 文件名以系列名开头：「哥斯拉 剧场版」目录里是「哥斯拉 - M01 - 怪兽行星」
        let name = self.title.strip_suffix(" 剧场版").filter(|n| !n.trim().is_empty()).unwrap_or(&self.title);
        Some(film_path(library, &self.show_dir(library), name, film.number, film.subtitle.as_deref(), ext))
    }

    /// 衍生作品（剧场版、OVA 等）：整部放进系列的 `Specials`
    pub fn is_specials(&self) -> bool {
        self.season == 0
    }

    /// 视频的位置：正片按集号放进 `Season NN`；衍生作品和没有集号的视频放进 `Specials`，
    /// 按 [`special_path`] 取编号（会读目录，在阻塞线程里调用）
    pub fn video_path(&self, library: &Path, episode: Option<u32>, ext: &str, src: &Path) -> PathBuf {
        if episode == Some(1)
            && let Some(path) = self.film_path(library, ext)
        {
            return path;
        }
        match episode.filter(|_| !self.is_specials()) {
            Some(ep) => self.episode(library, ep, ext),
            None => special_path(library, &self.title, self.year, ext, src),
        }
    }

    pub fn show_dir(&self, library: &Path) -> PathBuf {
        show_dir(library, &self.title, self.year)
    }

    /// 本部第 `episode` 集的位置（集号加上本部在这一季里的偏移）
    pub fn episode(&self, library: &Path, episode: u32, ext: &str) -> PathBuf {
        episode_path(library, &self.title, self.year, self.season, episode.saturating_add(self.offset), ext)
    }
}

/// 系列第一季的信息（写番剧目录的信息文件用）
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Root {
    pub id: i64,
    pub name: String,
    pub name_cn: String,
    pub air_date: Option<String>,
}

impl Root {
    pub fn display_name(&self) -> &str {
        if self.name_cn.trim().is_empty() { &self.name } else { &self.name_cn }
    }

    /// 信息文件里的番剧名，与目录名一致不带季数
    pub fn series_name(&self) -> String {
        series_title(self.display_name())
    }
}

/// 已解析的目录；番剧不在 `anime` 表时为空
pub async fn folder(db: &SqlitePool, anime_id: i64) -> AppResult<Option<Folder>> {
    let row: Option<FolderRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {FOLDER_COLUMNS} FROM anime a LEFT JOIN anime_series sr ON sr.anime_id = a.id WHERE a.id = ?"
    )))
    .bind(anime_id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(title, year, season, offset, film_no, film_title)| Folder::from_row(title, year.as_deref(), season, offset).with_film(film_no, film_title)))
}

/// 系列第一季；尚未解析时为本番自己
pub async fn root(db: &SqlitePool, anime_id: i64) -> AppResult<Option<Root>> {
    Ok(sqlx::query_as(
        "SELECT COALESCE(sr.root_id, a.id) AS id,
                CASE WHEN sr.root_name IS NULL THEN a.name ELSE sr.root_name END AS name,
                CASE WHEN sr.root_name IS NULL THEN a.name_cn ELSE COALESCE(sr.root_name_cn, '') END AS name_cn,
                CASE WHEN sr.root_name IS NULL THEN a.air_date ELSE sr.root_air_date END AS air_date
         FROM anime a LEFT JOIN anime_series sr ON sr.anime_id = a.id WHERE a.id = ?",
    )
    .bind(anime_id)
    .fetch_optional(db)
    .await?)
}

/// 当前的解析规则版本：规则变化时加一，旧记录在后台重新解析（解析前沿用旧记录，目录不变）
pub const RESOLVER_VERSION: i64 = 7;

/// 解析并记下番剧所属系列（已按当前规则解析过的不再请求）。返回是否新记下或更新。
pub async fn resolve(db: &SqlitePool, bangumi: &Bangumi, anime_id: i64) -> AppResult<bool> {
    let known: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM anime_series WHERE anime_id = ? AND version >= ?")
        .bind(anime_id)
        .bind(RESOLVER_VERSION)
        .fetch_optional(db)
        .await?;
    let exists: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM anime WHERE id = ?").bind(anime_id).fetch_optional(db).await?;
    if known.is_some() || exists.is_none() {
        return Ok(false);
    }
    let found = bangumi.series_root(anime_id).await?;
    let (mut root, place, regular) = (found.root, found.place, found.regular);
    let (mut season, mut offset) = (place.season, place.offset);
    // 追溯停在了标着季数的一季（Bangumi 关系缺失）：季数已按番名算，并入已有的同名系列目录
    let marked = [root.name_cn.as_str(), root.name.as_str()]
        .into_iter()
        .find_map(season_number)
        .filter(|n| regular && *n > 1);
    if marked.is_some() {
        if let Some(first) = known_first_season(db, &root.name_cn, &root.name, anime_id).await? {
            root = first;
        }
    }
    // 这一季的这一段已归给了别的番（关系或番名有歧义）：两部番同季同偏移会互相覆盖同名集，改为独立目录。
    // 只看按当前规则解析的记录：旧记录稍后也会重新解析，不能挡住新的归属
    let taken: Option<(i64,)> =
        sqlx::query_as("SELECT anime_id FROM anime_series WHERE root_id = ? AND season = ? AND episode_offset = ? AND anime_id <> ? AND version >= ? LIMIT 1")
            .bind(root.id)
            .bind(i64::from(season))
            .bind(i64::from(offset))
            .bind(anime_id)
            .bind(RESOLVER_VERSION)
            .fetch_optional(db)
            .await?
            .filter(|_| season > 0); // 衍生作品都放 Specials，编号各取空号，不会冲突
    if let Some((other,)) = taken {
        tracing::warn!(anime_id, other, root = root.id, season, "系列中这一季已被占用，按独立番剧整理");
        root.id = anime_id;
        season = 1;
        offset = 0;
    }
    let own = root.id == anime_id;
    // 没有正篇的剧场版系列另起目录名（「哥斯拉 剧场版」），第一部自己也用这个名字
    let (root_name, root_name_cn, root_air_date) = match (&found.folder, own) {
        (Some((name, name_cn)), _) => (Some(name.as_str()), Some(name_cn.as_str()), root.air_date.as_deref()),
        (None, true) => (None, None, None),
        (None, false) => (Some(root.name.as_str()), Some(root.name_cn.as_str()), root.air_date.as_deref()),
    };
    // 剧场版按上映顺序编号：Bangumi 上系列的剧场版，加上已记下的同系列剧场版（关联不全时补上）
    let film = match found.film.filter(|_| season == 0) {
        Some(info) => {
            let known: Vec<(i64, Option<String>)> = sqlx::query_as(
                "SELECT sr.anime_id, a.air_date FROM anime_series sr JOIN anime a ON a.id = sr.anime_id
                 WHERE sr.root_id = ? AND sr.season = 0 AND sr.film_no IS NOT NULL AND sr.anime_id <> ?",
            )
            .bind(root.id)
            .bind(anime_id)
            .fetch_all(db)
            .await?;
            let mut films = info.films;
            for (id, air) in known {
                if !films.iter().any(|f| f.id == id) {
                    films.push(crate::providers::bangumi::FilmEntry {
                        id,
                        date: air.as_deref().and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
                    });
                }
            }
            films.sort_by_key(|f| (f.date.is_none(), f.date, f.id));
            Some((films, info.subtitle))
        }
        None => None,
    };
    let film_no = film
        .as_ref()
        .and_then(|(films, _)| films.iter().position(|f| f.id == anime_id))
        .map(|i| i as i64 + 1);
    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season, episode_offset, version, film_no, film_title)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(anime_id) DO UPDATE SET root_id = excluded.root_id, root_name = excluded.root_name, root_name_cn = excluded.root_name_cn,
             root_air_date = excluded.root_air_date, season = excluded.season, episode_offset = excluded.episode_offset,
             version = excluded.version, film_no = excluded.film_no, film_title = excluded.film_title, resolved_at = CURRENT_TIMESTAMP",
    )
    .bind(anime_id)
    .bind(root.id)
    .bind(root_name)
    .bind(root_name_cn)
    .bind(root_air_date)
    .bind(i64::from(season))
    .bind(i64::from(offset))
    .bind(RESOLVER_VERSION)
    .bind(film_no)
    .bind(film.as_ref().and_then(|(_, sub)| sub.as_deref()))
    .execute(&mut *tx)
    .await?;
    // 新加入的剧场版插在中间时，同系列已记下的剧场版顺延（文件由媒体库整理按新编号改名）
    if let Some((films, _)) = &film {
        for (i, f) in films.iter().enumerate().filter(|(_, f)| f.id != anime_id) {
            sqlx::query("UPDATE anime_series SET film_no = ? WHERE anime_id = ? AND root_id = ? AND season = 0 AND film_no IS NOT NULL AND film_no <> ?")
                .bind(i as i64 + 1)
                .bind(f.id)
                .bind(root.id)
                .bind(i as i64 + 1)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    match (own, season) {
        (true, _) => {}
        (false, 0) => tracing::info!(anime_id, root = root.id, "衍生作品归入系列 Specials"),
        (false, _) => tracing::info!(anime_id, root = root.id, season, offset, "续作归入系列目录"),
    }
    Ok(true)
}

/// 番名里的分隔符与括号
fn is_separator(c: char) -> bool {
    c.is_whitespace() || "：:-－—·・~～!！?？,，、/／|｜「」『』()（）[]【】.。".contains(c)
}

/// 去掉「剧场版」「劇場版」字样与多余空白
fn without_film_word(s: &str) -> String {
    let s = s.replace("剧场版", " ").replace("劇場版", " ");
    s.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches(is_separator).to_owned()
}

/// 没有正篇的剧场版系列的系列名：各部番名的共同开头（「哥斯拉 怪兽行星」「哥斯拉 决战之都」→「哥斯拉」），
/// 不截断英文单词，去掉「剧场版」字样；不足两个字时为 None
pub fn film_series_base(names: &[&str]) -> Option<String> {
    let names: Vec<Vec<char>> = names
        .iter()
        .map(|n| without_film_word(n).chars().collect())
        .filter(|n: &Vec<char>| !n.is_empty())
        .collect();
    let (first, rest) = names.split_first()?;
    if rest.is_empty() {
        return None;
    }
    let len = rest.iter().map(|n| first.iter().zip(n).take_while(|(a, b)| a == b).count()).min().unwrap_or(0);
    let mut prefix = first[..len].to_vec();
    let continues = |n: &Vec<char>| n.get(len).is_some_and(char::is_ascii_alphanumeric);
    if prefix.last().is_some_and(char::is_ascii_alphanumeric) && names.iter().any(continues) {
        while prefix.last().is_some_and(char::is_ascii_alphanumeric) {
            prefix.pop();
        }
    }
    let base: String = prefix.into_iter().collect();
    let base = base.trim_matches(is_separator).trim().to_owned();
    (normalize(&base).chars().count() >= 2).then_some(base)
}

/// 剧场版的副标题：番名去掉系列名（「名侦探柯南 计时引爆摩天楼」→「计时引爆摩天楼」）。
/// 番名不以系列名开头时去掉与系列名共同的开头（至少 4 个字），都没有时用整个番名；只剩系列名时为 None
pub fn film_subtitle(name: &str, series: &str) -> Option<String> {
    let name = without_film_word(name);
    let key: Vec<char> = normalize(&without_film_word(series)).chars().collect();
    let (mut matched, mut cut) = (0, 0);
    for (pos, c) in name.char_indices() {
        if matched == key.len() {
            break;
        }
        if !c.is_alphanumeric() {
            continue;
        }
        if !normalize(&c.to_string()).starts_with(key[matched]) {
            break;
        }
        matched += 1;
        cut = pos + c.len_utf8();
    }
    let rest = if !key.is_empty() && (matched == key.len() || matched >= 4) {
        &name[cut..]
    } else {
        name.as_str()
    };
    let rest = rest.trim_matches(is_separator).trim();
    // 只剩续作序号（「罗小黑战记2」→「2」）时编号已经说明了
    (!rest.is_empty() && !rest.chars().all(|c| c.is_ascii_digit())).then(|| rest.to_owned())
}

/// 已解析为系列第一季、去掉季数后番名相同的番剧
async fn known_first_season(db: &SqlitePool, name_cn: &str, name: &str, exclude: i64) -> AppResult<Option<crate::models::anime::AnimeSummary>> {
    let key = |s: &str| normalize(&strip_season(s));
    let wanted: Vec<String> = [name_cn, name]
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .map(key)
        .filter(|k| k.chars().count() >= 2)
        .collect();
    let rows: Vec<(i64, String, String, Option<String>)> = sqlx::query_as(
        "SELECT a.id, a.name, a.name_cn, a.air_date FROM anime_series sr JOIN anime a ON a.id = sr.anime_id
         WHERE sr.root_id = sr.anime_id AND sr.season = 1 AND a.id <> ? ORDER BY a.air_date",
    )
    .bind(exclude)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .find(|(_, n, cn, _)| {
            [cn.as_str(), n.as_str()]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .any(|s| wanted.contains(&key(s)))
        })
        .map(|(id, name, name_cn, air_date)| crate::models::anime::AnimeSummary {
            id,
            name,
            name_cn,
            cover: None,
            air_date,
            air_weekday: None,
            score: None,
            rank: None,
            eps: None,
            platform: None,
            popularity: 0,
            airing: None,
        }))
}

/// 媒体库里有文件或有订阅、但还没按当前规则解析系列的番剧逐个解析（失败的下次再试）。返回新解析的数量。
pub async fn resolve_pending(db: &SqlitePool, bangumi: &Bangumi) -> AppResult<usize> {
    let ids: Vec<(i64,)> = sqlx::query_as(
        "SELECT a.id FROM anime a WHERE NOT EXISTS (SELECT 1 FROM anime_series sr WHERE sr.anime_id = a.id AND sr.version >= ?)
           AND (EXISTS (SELECT 1 FROM media_file m WHERE m.anime_id = a.id AND m.missing = 0)
                OR EXISTS (SELECT 1 FROM subscription s WHERE s.anime_id = a.id))
         ORDER BY a.air_date IS NULL, a.air_date",
    )
    .bind(RESOLVER_VERSION)
    .fetch_all(db)
    .await?;
    let mut n = 0;
    for (id,) in ids {
        match resolve(db, bangumi, id).await {
            Ok(true) => n += 1,
            Ok(false) => {}
            // 连不上 Bangumi：不再逐个等超时，以免拖住启动，剩下的下次再试
            Err(e @ crate::core::AppError::Network(_)) => {
                tracing::warn!(id, error = %e, "解析番剧所属系列失败，其余的下次再试");
                break;
            }
            // 条目已删除、数据格式不对等只影响这一部：跳过，不耽误后面的
            Err(e) => tracing::warn!(id, error = %e, "解析番剧所属系列失败，下次再试"),
        }
    }
    Ok(n)
}

/// 扫描到 `<系列目录>/Season NN/` 下的文件时，按季数与这一季里的集号找到对应的那部番，返回（番剧，本部集号）。
/// 一季分几部分时，集号落在哪一部的范围就是哪一部；没有集号时取这一季的第一部
pub async fn season_of_series(db: &SqlitePool, root_id: i64, season: i64, episode: Option<i64>) -> AppResult<Option<(i64, Option<i64>)>> {
    let row: Option<(i64, i64)> = sqlx::query_as(
        "SELECT anime_id, episode_offset FROM anime_series WHERE root_id = ? AND season = ? AND episode_offset < ?
         ORDER BY episode_offset DESC, anime_id LIMIT 1",
    )
    .bind(root_id)
    .bind(season)
    .bind(episode.unwrap_or(1))
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(id, offset)| (id, episode.map(|e| e - offset))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database;
    use crate::providers::bangumi::tests::{cache, subject};
    use crate::providers::http::Http;
    use serde_json::json;
    use std::sync::Arc;

    async fn named(db: &SqlitePool, id: i64, name: &str, name_cn: &str, date: &str) {
        cache(
            db,
            &format!("/v0/subjects/{id}"),
            json!({"id": id, "name": name, "name_cn": name_cn, "date": date, "eps": 12, "platform": "TV"}),
        )
        .await;
        sqlx::query("INSERT OR IGNORE INTO anime (id, name, name_cn, air_date) VALUES (?, ?, ?, ?)")
            .bind(id)
            .bind(name)
            .bind(name_cn)
            .bind(date)
            .execute(db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn sequels_share_the_first_season_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let db = database::connect(&tmp.path().join("test.db")).await.unwrap();
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        named(&db, 1, "進撃の巨人", "进击的巨人", "2013-04-06").await;
        named(&db, 2, "進撃の巨人 Season 2", "进击的巨人 第二季", "2017-04-01").await;
        named(&db, 3, "進撃の巨人 Season 3", "进击的巨人 第三季", "2018-07-22").await;
        // 剧场版夹在中间、另有名字完全不同的前传：都不算上一季
        cache(
            &db,
            "/v0/subjects/9",
            json!({"id": 9, "name": "劇場版 進撃の巨人", "date": "2015-06-27", "platform": "劇場版"}),
        )
        .await;
        subject(&db, 8, "別の作品", "2010-01-01", 12).await;
        cache(
            &db,
            "/v0/subjects/1/subjects",
            json!([{"id": 2, "type": 2, "relation": "续集"}, {"id": 8, "type": 2, "relation": "前传"}]),
        )
        .await;
        cache(
            &db,
            "/v0/subjects/2/subjects",
            json!([{"id": 1, "type": 2, "relation": "前传"}, {"id": 9, "type": 2, "relation": "前传"}]),
        )
        .await;
        cache(&db, "/v0/subjects/3/subjects", json!([{"id": 2, "type": 2, "relation": "前传"}])).await;

        for id in [1, 2, 3] {
            assert!(resolve(&db, &bangumi, id).await.unwrap());
        }
        assert!(!resolve(&db, &bangumi, 3).await.unwrap(), "已解析的不再请求");
        let lib = Path::new("/lib");
        let s1 = folder(&db, 1).await.unwrap().unwrap();
        let s3 = folder(&db, 3).await.unwrap().unwrap();
        assert_eq!(s1.episode(lib, 1, "mkv"), Path::new("/lib/进击的巨人 (2013)/Season 01/进击的巨人 - S01E01.mkv"));
        assert_eq!(s3.episode(lib, 5, "mkv"), Path::new("/lib/进击的巨人 (2013)/Season 03/进击的巨人 - S03E05.mkv"));
        assert_eq!(folder(&db, 2).await.unwrap().unwrap().season, 2);
        let r = root(&db, 3).await.unwrap().unwrap();
        assert_eq!((r.id, r.display_name(), r.air_date.as_deref()), (1, "进击的巨人", Some("2013-04-06")));
        assert_eq!(season_of_series(&db, 1, 2, Some(5)).await.unwrap(), Some((2, Some(5))));
        // 一季分两部分：集号落在第二部分的范围里就是第二部分，集号换回本部编号
        named(&db, 20, "進撃の巨人 Season 3 Part.2", "进击的巨人 第三季 Part.2", "2019-04-29").await;
        sqlx::query("INSERT INTO anime_series (anime_id, root_id, root_name, season, episode_offset, version) VALUES (20, 1, 'x', 3, 12, ?)")
            .bind(RESOLVER_VERSION)
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(season_of_series(&db, 1, 3, Some(12)).await.unwrap(), Some((3, Some(12))));
        assert_eq!(season_of_series(&db, 1, 3, Some(13)).await.unwrap(), Some((20, Some(1))));
        sqlx::query("DELETE FROM anime_series WHERE anime_id = 20").execute(&db).await.unwrap();

        // 关系缺失、但番名写了季数：季数以番名为准，并入已解析的同名第一季目录，目录名不带季数
        named(&db, 7, "進撃の巨人 The Final Season", "进击的巨人 第四季", "2020-12-07").await;
        cache(&db, "/v0/subjects/7/subjects", json!([])).await;
        resolve(&db, &bangumi, 7).await.unwrap();
        assert_eq!(
            folder(&db, 7).await.unwrap().unwrap().episode(lib, 2, "mkv"),
            Path::new("/lib/进击的巨人 (2013)/Season 04/进击的巨人 - S04E02.mkv")
        );
        // 「第N部分」是某一季的后半段，不是季数：关系缺失时看不出属于哪一季，单独成目录，目录名不留残字
        named(&db, 13, "Shingeki Part 5", "进击的巨人 第5部分", "2023-03-04").await;
        cache(&db, "/v0/subjects/13/subjects", json!([])).await;
        resolve(&db, &bangumi, 13).await.unwrap();
        assert_eq!(
            folder(&db, 13).await.unwrap().unwrap().episode(lib, 1, "mkv"),
            Path::new("/lib/进击的巨人 (2023)/Season 01/进击的巨人 - S01E01.mkv")
        );
        named(&db, 10, "Other 2", "其他番 第二季", "2022-01-01").await;
        cache(&db, "/v0/subjects/10/subjects", json!([])).await;
        resolve(&db, &bangumi, 10).await.unwrap();
        assert_eq!(
            folder(&db, 10).await.unwrap().unwrap(),
            Folder {
                title: "其他番".into(),
                year: Some(2022),
                season: 2,
                offset: 0,
                film: None,
            }
        );

        // 前传关系缺失、番名季数与已归入的第二季相同的另一条目：不能同季，改为独立目录
        named(&db, 12, "Shingeki", "进击的巨人 第二季", "2017-10-01").await;
        cache(&db, "/v0/subjects/12/subjects", json!([])).await;
        resolve(&db, &bangumi, 12).await.unwrap();
        assert_eq!(
            folder(&db, 12).await.unwrap().unwrap(),
            Folder {
                title: "进击的巨人".into(),
                year: Some(2017),
                season: 1,
                offset: 0,
                film: None,
            }
        );

        // 番名带季数的 OVA 不算一季：不并入系列，避免与正篇集号冲突
        cache(
            &db,
            "/v0/subjects/11",
            json!({"id": 11, "name": "其他番 第二季 OVA", "date": "2023-01-01", "platform": "OVA"}),
        )
        .await;
        // 关系也放进缓存：测试不联网（连不上时 Windows 要等到超时才失败）
        cache(&db, "/v0/subjects/11/subjects", json!([])).await;
        sqlx::query("INSERT INTO anime (id, name) VALUES (11, '其他番 第二季 OVA')")
            .execute(&db)
            .await
            .unwrap();
        resolve(&db, &bangumi, 11).await.unwrap();
        assert_eq!(
            folder(&db, 11).await.unwrap().unwrap(),
            Folder {
                title: "其他番 OVA".into(),
                year: None,
                season: 1,
                offset: 0,
                film: None,
            }
        );

        // 前传有两部 TV：不确定是哪一季，按独立番剧处理
        named(&db, 4, "Show 2", "", "2020-01-01").await;
        named(&db, 5, "Show", "", "2018-01-01").await;
        named(&db, 6, "Show Zero", "", "2019-01-01").await;
        cache(
            &db,
            "/v0/subjects/4/subjects",
            json!([{"id": 5, "type": 2, "relation": "前传"}, {"id": 6, "type": 2, "relation": "前传"}]),
        )
        .await;
        resolve(&db, &bangumi, 4).await.unwrap();
        assert_eq!(
            folder(&db, 4).await.unwrap().unwrap(),
            Folder {
                title: "Show 2".into(),
                year: Some(2020),
                season: 1,
                offset: 0,
                film: None,
            }
        );
    }

    async fn movie(db: &SqlitePool, id: i64, name_cn: &str, date: &str, platform: &str) {
        cache(
            db,
            &format!("/v0/subjects/{id}"),
            json!({"id": id, "name": name_cn, "name_cn": name_cn, "date": date, "platform": platform}),
        )
        .await;
        sqlx::query("INSERT OR IGNORE INTO anime (id, name, name_cn, air_date) VALUES (?, ?, ?, ?)")
            .bind(id)
            .bind(name_cn)
            .bind(name_cn)
            .bind(date)
            .execute(db)
            .await
            .unwrap();
    }

    #[test]
    fn film_names_and_subtitles() {
        assert_eq!(
            film_series_base(&["哥斯拉 怪兽行星", "哥斯拉 决战之都", "哥斯拉：噬星者"]).as_deref(),
            Some("哥斯拉")
        );
        assert_eq!(
            film_series_base(&["GODZILLA 怪獣惑星", "GODZILLA 決戦機動増殖都市"]).as_deref(),
            Some("GODZILLA")
        );
        assert_eq!(film_series_base(&["Godzilla Planet", "Godzillas"]), None, "不截断英文单词");
        assert_eq!(film_series_base(&["剧场版 某某 前篇", "剧场版 某某 后篇"]).as_deref(), Some("某某"));
        assert_eq!(film_series_base(&["只有一部"]), None);
        for (name, series, sub) in [
            ("名侦探柯南 计时引爆摩天楼", "名侦探柯南", Some("计时引爆摩天楼")),
            ("名侦探柯南：两位名侦探", "名侦探柯南", Some("两位名侦探")),
            ("剧场版 刀剑神域 进击篇 无星之夜的咏叹调", "刀剑神域", Some("进击篇 无星之夜的咏叹调")),
            ("青春猪头少年不会梦到怀梦美少女", "青春猪头少年不会梦到兔女郎学姐", Some("怀梦美少女")),
            ("魔法少女奈叶 The MOVIE 1st", "魔法少女奈叶", Some("The MOVIE 1st")),
            ("名偵探柯南 業火的向日葵", "名侦探柯南", Some("業火的向日葵")),
            ("罗小黑战记", "罗小黑战记", None),
            ("罗小黑战记2", "罗小黑战记", None),
            ("完全不同的名字", "名侦探柯南", Some("完全不同的名字")),
        ] {
            assert_eq!(film_subtitle(name, series).as_deref(), sub, "{name}");
        }
    }

    #[tokio::test]
    async fn films_follow_release_order_of_the_whole_series() {
        let tmp = tempfile::tempdir().unwrap();
        let db = database::connect(&tmp.path().join("test.db")).await.unwrap();
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        named(&db, 899, "名探偵コナン", "名侦探柯南", "1996-01-08").await;
        movie(&db, 1, "名侦探柯南 计时引爆摩天楼", "1997-04-19", "剧场版").await;
        movie(&db, 2, "名侦探柯南 第14号目标", "1998-04-18", "剧场版").await;
        movie(&db, 3, "名侦探柯南 世纪末的魔术师", "1999-04-17", "剧场版").await;
        // 总集篇、角色出演（联动）的剧场版不占编号；OVA 不是剧场版
        movie(&db, 4, "名侦探柯南 绯色的不在场证明", "1998-01-01", "剧场版").await;
        movie(&db, 5, "鲁邦三世VS名侦探柯南 剧场版", "1998-02-01", "剧场版").await;
        movie(&db, 6, "名侦探柯南 16名嫌疑犯", "1998-03-01", "OVA").await;
        // 片长不足 40 分钟的短片（天文馆影片）也标着剧场版，不占编号
        cache(
            &db,
            "/v0/subjects/7",
            json!({"id": 7, "name": "星影", "name_cn": "名侦探柯南 星影的魔术师", "date": "1998-09-16", "platform": "剧场版", "eps": 1,
                   "infobox": [{"key": "片长", "value": "25分钟"}]}),
        )
        .await;
        let rel = |pairs: &[(&str, i64)]| json!(pairs.iter().map(|(r, id)| json!({"id": id, "type": 2, "relation": r})).collect::<Vec<_>>());
        cache(
            &db,
            "/v0/subjects/899/subjects",
            rel(&[
                ("番外篇", 3),
                ("总集篇", 4),
                ("角色出演", 5),
                ("番外篇", 6),
                ("番外篇", 7),
                ("番外篇", 1),
                ("番外篇", 2),
            ]),
        )
        .await;
        for id in [1, 2, 3] {
            cache(&db, &format!("/v0/subjects/{id}/subjects"), rel(&[("番外篇", 899)])).await;
        }
        // 先解析第 3 部：编号由系列里全部剧场版的上映顺序决定，与解析、下载先后无关
        resolve(&db, &bangumi, 3).await.unwrap();
        resolve(&db, &bangumi, 1).await.unwrap();
        let film = |id| {
            let db = db.clone();
            async move { folder(&db, id).await.unwrap().unwrap().film.unwrap() }
        };
        assert_eq!(
            film(3).await,
            Film {
                number: 3,
                subtitle: Some("世纪末的魔术师".into())
            }
        );
        assert_eq!(
            film(1).await,
            Film {
                number: 1,
                subtitle: Some("计时引爆摩天楼".into())
            }
        );
    }

    #[tokio::test]
    async fn film_series_without_tv_share_the_first_film_specials() {
        let tmp = tempfile::tempdir().unwrap();
        let db = database::connect(&tmp.path().join("test.db")).await.unwrap();
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        let film = |id: i64, name: &'static str, name_cn: &'static str, date: &'static str| {
            let db = db.clone();
            async move {
                cache(
                    &db,
                    &format!("/v0/subjects/{id}"),
                    json!({"id": id, "name": name, "name_cn": name_cn, "date": date, "eps": 1, "platform": "剧场版"}),
                )
                .await;
                sqlx::query("INSERT OR IGNORE INTO anime (id, name, name_cn, air_date) VALUES (?, ?, ?, ?)")
                    .bind(id)
                    .bind(name)
                    .bind(name_cn)
                    .bind(date)
                    .execute(&db)
                    .await
                    .unwrap();
            }
        };
        // GODZILLA 三部曲：经「不同演绎」连到 1978 年的 TV 版，英文名开头相同，但不是同一个系列
        film(1, "GODZILLA 怪獣惑星", "哥斯拉 怪兽行星", "2017-11-17").await;
        film(2, "GODZILLA 決戦機動増殖都市", "哥斯拉 决战之都", "2018-05-18").await;
        film(3, "GODZILLA 星を喰う者", "哥斯拉 噬星者", "2018-11-09").await;
        film(5, "ゴジラ単発", "单独的剧场版", "2020-01-01").await;
        named(&db, 9, "Godzilla (1978 TV series)", "哥斯拉（1978版动画）", "1978-09-09").await;
        cache(
            &db,
            "/v0/subjects/4",
            json!({"id": 4, "name": "ゴジラ新作アニメシリーズ", "name_cn": "哥斯拉 新作动画系列", "date": "2027-01-01", "platform": "其他"}),
        )
        .await;
        let rel = |pairs: &[(&str, i64)]| json!(pairs.iter().map(|(r, id)| json!({"id": id, "type": 2, "relation": r})).collect::<Vec<_>>());
        cache(&db, "/v0/subjects/1/subjects", rel(&[("不同演绎", 4), ("续集", 2)])).await;
        cache(&db, "/v0/subjects/2/subjects", rel(&[("前传", 1), ("续集", 3)])).await;
        cache(&db, "/v0/subjects/3/subjects", rel(&[("前传", 2)])).await;
        cache(&db, "/v0/subjects/4/subjects", rel(&[("不同演绎", 1), ("不同演绎", 9)])).await;
        cache(&db, "/v0/subjects/5/subjects", json!([])).await;
        cache(&db, "/v0/subjects/9/subjects", rel(&[("不同演绎", 4)])).await;
        for id in [1, 2, 3, 5] {
            resolve(&db, &bangumi, id).await.unwrap();
        }
        let lib = tmp.path().join("lib");
        let src = tmp.path().join("movie.mkv");
        for id in [1, 2, 3] {
            let f = folder(&db, id).await.unwrap().unwrap();
            assert!(f.is_specials() && f.title == "哥斯拉 剧场版", "{id}: {f:?}");
        }
        // 文件名用目录名（系列名）开头，编号按上映顺序、带副标题
        let path = |id| {
            let (db, lib, src) = (db.clone(), lib.clone(), src.clone());
            async move { folder(&db, id).await.unwrap().unwrap().video_path(&lib, Some(1), "mkv", &src) }
        };
        assert_eq!(path(1).await, lib.join("哥斯拉 剧场版 (2017)/Specials/哥斯拉 - M01 - 怪兽行星.mkv"));
        assert_eq!(path(3).await, lib.join("哥斯拉 剧场版 (2017)/Specials/哥斯拉 - M03 - 噬星者.mkv"));
        let alone = folder(&db, 5).await.unwrap().unwrap();
        assert!(alone.is_specials() && alone.title == "单独的剧场版", "{alone:?}");
        assert_eq!(path(5).await, lib.join("单独的剧场版 (2020)/Specials/单独的剧场版 - M01.mkv"));
    }

    #[tokio::test]
    async fn independent_works_keep_their_own_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let db = database::connect(&tmp.path().join("test.db")).await.unwrap();
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        named(&db, 1, "ドラゴンボール", "龙珠", "1986-02-26").await;
        named(&db, 2, "ドラゴンボールZ", "龙珠Z", "1989-04-26").await;
        named(&db, 3, "ドラゴンボール超", "龙珠超", "2015-07-05").await;
        named(&db, 4, "ドラゴンボールDAIMA", "龙珠大魔", "2024-10-11").await;
        named(&db, 5, "ドラゴンボール超 銀河パトロール", "龙珠超 银河巡警篇", "2026-01-01").await;
        let rel = |pairs: &[(&str, i64)]| json!(pairs.iter().map(|(r, id)| json!({"id": id, "type": 2, "relation": r})).collect::<Vec<_>>());
        cache(&db, "/v0/subjects/1/subjects", rel(&[("续集", 2)])).await;
        cache(&db, "/v0/subjects/2/subjects", rel(&[("前传", 1), ("续集", 3), ("续集", 4)])).await;
        cache(&db, "/v0/subjects/3/subjects", rel(&[("前传", 2), ("续集", 5)])).await;
        cache(&db, "/v0/subjects/4/subjects", rel(&[("前传", 2)])).await;
        cache(&db, "/v0/subjects/5/subjects", rel(&[("前传", 3)])).await;
        for id in 1..=5 {
            resolve(&db, &bangumi, id).await.unwrap();
        }
        let f = |title: &str, year, season| Folder {
            title: title.into(),
            year: Some(year),
            season,
            offset: 0,
            film: None,
        };
        assert_eq!(folder(&db, 2).await.unwrap().unwrap(), f("龙珠Z", 1989, 1));
        assert_eq!(folder(&db, 3).await.unwrap().unwrap(), f("龙珠超", 2015, 1));
        assert_eq!(folder(&db, 4).await.unwrap().unwrap(), f("龙珠大魔", 2024, 1));
        assert_eq!(folder(&db, 5).await.unwrap().unwrap(), f("龙珠超", 2015, 2), "同名加篇章名仍是续季");

        // 剧场版直接关联龙珠超、另经「相同世界观」关联龙珠：归入直接关联的龙珠超
        cache(
            &db,
            "/v0/subjects/6",
            json!({"id": 6, "name": "ドラゴンボール超 ブロリー", "name_cn": "龙珠超 布罗利", "date": "2018-12-14", "platform": "剧场版"}),
        )
        .await;
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (6, 'ドラゴンボール超 ブロリー', '龙珠超 布罗利')")
            .execute(&db)
            .await
            .unwrap();
        cache(&db, "/v0/subjects/6/subjects", rel(&[("前传", 3), ("相同世界观", 7)])).await;
        cache(
            &db,
            "/v0/subjects/7",
            json!({"id": 7, "name": "ドラゴンボール 神龍の伝説", "name_cn": "龙珠 神龙传说", "date": "1986-12-20", "platform": "剧场版"}),
        )
        .await;
        cache(&db, "/v0/subjects/7/subjects", rel(&[("主线故事", 1)])).await;
        resolve(&db, &bangumi, 6).await.unwrap();
        let movie = folder(&db, 6).await.unwrap().unwrap();
        assert!(movie.is_specials() && movie.title == "龙珠超", "{movie:?}");
    }

    #[tokio::test]
    async fn derivatives_join_series_specials_and_chain_passes_through_movies() {
        let tmp = tempfile::tempdir().unwrap();
        let db = database::connect(&tmp.path().join("test.db")).await.unwrap();
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));
        // 刀剑神域：第二季 → 剧场版「序列之争」→ 爱丽丝篇 → 异界战争；外传与恶搞衍生番名不同，不并入
        named(&db, 1, "SAO", "刀剑神域", "2012-07-07").await;
        named(&db, 2, "SAO II", "刀剑神域 第二季", "2014-07-05").await;
        movie(&db, 3, "刀剑神域 序列之争", "2017-02-18", "剧场版").await;
        named(&db, 4, "SAO Alicization", "刀剑神域 爱丽丝篇", "2018-10-06").await;
        named(&db, 5, "SAO WoU", "刀剑神域 爱丽丝篇 异界战争", "2019-10-12").await;
        movie(&db, 6, "剧场版 刀剑神域 进击篇 无星之夜的咏叹调", "2021-10-30", "剧场版").await;
        movie(&db, 7, "掉线神域", "2015-01-01", "WEB").await;
        movie(&db, 8, "日在校园OVA 情人节", "2008-02-14", "OVA").await;
        let rel = |pairs: &[(&str, i64)]| json!(pairs.iter().map(|(r, id)| json!({"id": id, "type": 2, "relation": r})).collect::<Vec<_>>());
        cache(&db, "/v0/subjects/1/subjects", rel(&[("续集", 2)])).await;
        cache(&db, "/v0/subjects/2/subjects", rel(&[("前传", 1), ("续集", 3), ("衍生", 7)])).await;
        cache(&db, "/v0/subjects/3/subjects", rel(&[("前传", 2), ("续集", 4)])).await;
        cache(&db, "/v0/subjects/4/subjects", rel(&[("前传", 3), ("续集", 5)])).await;
        cache(&db, "/v0/subjects/5/subjects", rel(&[("前传", 4)])).await;
        cache(&db, "/v0/subjects/6/subjects", rel(&[("主线故事", 1), ("续集", 9)])).await;
        cache(
            &db,
            "/v0/subjects/9",
            json!({"id": 9, "name": "SAO P2", "name_cn": "剧场版 刀剑神域 进击篇 黯淡黄昏的谐谑曲", "date": "2022-09-10", "platform": "剧场版"}),
        )
        .await;
        cache(&db, "/v0/subjects/9/subjects", rel(&[("前传", 6)])).await;
        cache(&db, "/v0/subjects/8/subjects", rel(&[])).await;
        // 续作剧场版只关联前一部剧场版（副标题不同），途经它找到正篇
        cache(
            &db,
            "/v0/subjects/11",
            json!({"id": 11, "name": "SAO P3", "name_cn": "剧场版 刀剑神域 进击篇 第三部", "date": "2024-01-01", "platform": "剧场版"}),
        )
        .await;
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (11, 'SAO P3', '剧场版 刀剑神域 进击篇 第三部')")
            .execute(&db)
            .await
            .unwrap();
        cache(&db, "/v0/subjects/11/subjects", rel(&[("前传", 9)])).await;

        for id in [1, 2, 3, 4, 5, 6, 8, 11] {
            resolve(&db, &bangumi, id).await.unwrap();
        }
        let lib = Path::new("/lib");
        let ep = |f: Folder, e| f.episode(lib, e, "mkv");
        assert_eq!(
            ep(folder(&db, 4).await.unwrap().unwrap(), 1),
            Path::new("/lib/刀剑神域 (2012)/Season 03/刀剑神域 - S03E01.mkv"),
            "穿过剧场版继续追溯"
        );
        // 异界战争接在爱丽丝篇的篇章名后面：同为第 3 季，集号接着爱丽丝篇的 12 集往下编
        assert_eq!(
            ep(folder(&db, 5).await.unwrap().unwrap(), 1),
            Path::new("/lib/刀剑神域 (2012)/Season 03/刀剑神域 - S03E13.mkv")
        );
        for movie in [3, 6, 11] {
            let f = folder(&db, movie).await.unwrap().unwrap();
            assert!(f.is_specials(), "{movie}");
            assert_eq!(f.show_dir(lib), Path::new("/lib/刀剑神域 (2012)"));
        }
        // 找不到正篇的 OVA 单独成目录
        assert_eq!(
            folder(&db, 8).await.unwrap().unwrap(),
            Folder {
                title: "日在校园OVA 情人节".into(),
                year: Some(2008),
                season: 1,
                offset: 0,
                film: None,
            }
        );

        // 旧规则留下的记录（version 1）会按当前规则重新解析并原地更新
        sqlx::query("UPDATE anime_series SET root_id = 4, root_name = 'SAO Alicization', root_name_cn = '刀剑神域 爱丽丝篇', season = 2, version = 1 WHERE anime_id = 5")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(folder(&db, 5).await.unwrap().unwrap().title, "刀剑神域 爱丽丝篇", "重新解析前沿用旧记录");
        assert!(resolve(&db, &bangumi, 5).await.unwrap());
        assert_eq!(
            folder(&db, 5).await.unwrap().unwrap(),
            Folder {
                title: "刀剑神域".into(),
                year: Some(2012),
                season: 3,
                offset: 12,
                film: None,
            }
        );

        // 只有 1 集的 TV 特别篇不算一季：归入 Specials，也不让后面的季数加一
        cache(
            &db,
            "/v0/subjects/10",
            json!({"id": 10, "name": "SAO EE", "name_cn": "刀剑神域 Extra Edition", "date": "2013-12-31", "eps": 1, "platform": "TV"}),
        )
        .await;
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (10, 'SAO EE', '刀剑神域 Extra Edition')")
            .execute(&db)
            .await
            .unwrap();
        cache(&db, "/v0/subjects/10/subjects", rel(&[("前传", 1), ("续集", 2)])).await;
        resolve(&db, &bangumi, 10).await.unwrap();
        assert!(folder(&db, 10).await.unwrap().unwrap().is_specials());

        // 剧场版按系列里的上映顺序编号、带副标题放进 Specials，不占正篇集号；不是剧场版的衍生作品按空号
        let tmp_lib = tmp.path().join("lib");
        let src = tmp.path().join("movie.mkv");
        std::fs::write(&src, b"m").unwrap();
        let f = folder(&db, 6).await.unwrap().unwrap();
        assert_eq!(
            f.video_path(&tmp_lib, Some(1), "mkv", &src),
            tmp_lib.join("刀剑神域 (2012)/Specials/刀剑神域 - M02 - 进击篇 无星之夜的咏叹调.mkv")
        );
        assert_eq!(
            folder(&db, 3).await.unwrap().unwrap().video_path(&tmp_lib, Some(1), "mkv", &src),
            tmp_lib.join("刀剑神域 (2012)/Specials/刀剑神域 - M01 - 序列之争.mkv")
        );
    }
}
