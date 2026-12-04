//! 番剧在媒体库中的归属：续作与第一季共用一个番剧目录（以第一季的名称与开播年份命名），
//! 按在系列中的季数放进 `Season NN`：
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

use super::fsutil::{episode_path, show_dir};
use crate::core::AppResult;
use crate::providers::bangumi::Bangumi;
use crate::subscription::matching::{normalize, season_number, strip_season};

/// 系列目录名：去掉季数标记后的番名（去掉后为空时保留原名）
pub fn series_title(title: &str) -> String {
    let stripped = strip_season(title);
    if stripped.trim().is_empty() { title.trim().to_owned() } else { stripped }
}

/// 与 `anime a` 一起查询时取目录信息：`LEFT JOIN anime_series sr ON sr.anime_id = a.id`。
/// 根是自己或尚未解析时用本番的名称与年份；季数未解析时为空（由调用方决定默认值）。
pub const FOLDER_COLUMNS: &str = "COALESCE(NULLIF(sr.root_name_cn, ''), NULLIF(sr.root_name, ''), NULLIF(a.name_cn, ''), a.name) AS folder_title,
    substr(CASE WHEN sr.root_name IS NULL THEN a.air_date ELSE sr.root_air_date END, 1, 4) AS folder_year, sr.season AS folder_season";

/// 一部番在媒体库中的位置
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// 番剧目录名（系列第一季的名称）
    pub title: String,
    pub year: Option<i32>,
    pub season: u32,
}

impl Folder {
    /// 目录名不带季数（「第二季」「Season 2」等）：季数只体现在 `Season NN`。
    /// 尚未解析系列时，季数取番名里的季数标记，没有则为第 1 季。
    pub fn from_row(title: String, year: Option<&str>, season: Option<i64>) -> Self {
        let marked = season_number(&title);
        Self {
            title: series_title(&title),
            year: year.and_then(|y| y.parse().ok()),
            season: season.and_then(|s| u32::try_from(s).ok()).filter(|s| *s >= 1).or(marked).unwrap_or(1),
        }
    }

    pub fn show_dir(&self, library: &Path) -> PathBuf {
        show_dir(library, &self.title, self.year)
    }

    pub fn episode(&self, library: &Path, episode: u32, ext: &str) -> PathBuf {
        episode_path(library, &self.title, self.year, self.season, episode, ext)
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
    let row: Option<(String, Option<String>, Option<i64>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {FOLDER_COLUMNS} FROM anime a LEFT JOIN anime_series sr ON sr.anime_id = a.id WHERE a.id = ?"
    )))
    .bind(anime_id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(title, year, season)| Folder::from_row(title, year.as_deref(), season)))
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

/// 解析并记下番剧所属系列（已解析过的不再请求）。返回是否新记下。
pub async fn resolve(db: &SqlitePool, bangumi: &Bangumi, anime_id: i64) -> AppResult<bool> {
    let known: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM anime_series WHERE anime_id = ?")
        .bind(anime_id)
        .fetch_optional(db)
        .await?;
    let exists: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM anime WHERE id = ?").bind(anime_id).fetch_optional(db).await?;
    if known.is_some() || exists.is_none() {
        return Ok(false);
    }
    let (mut root, mut season, regular) = bangumi.series_root(anime_id).await?;
    // 追溯停在了标着季数的一季（Bangumi 关系缺失）：季数以番名为准，并入已有的同名系列目录
    let marked = [root.name_cn.as_str(), root.name.as_str()]
        .into_iter()
        .find_map(season_number)
        .filter(|n| regular && *n > 1);
    if let Some(n) = marked {
        season += n - 1;
        if let Some(first) = known_first_season(db, &root.name_cn, &root.name, anime_id).await? {
            root = first;
        }
    }
    // 这一季已归给了别的番（关系或番名有歧义）：两部番同季会互相覆盖同名集，改为独立目录
    let taken: Option<(i64,)> = sqlx::query_as("SELECT anime_id FROM anime_series WHERE root_id = ? AND season = ? AND anime_id <> ? LIMIT 1")
        .bind(root.id)
        .bind(i64::from(season))
        .bind(anime_id)
        .fetch_optional(db)
        .await?;
    if let Some((other,)) = taken {
        tracing::warn!(anime_id, other, root = root.id, season, "系列中这一季已被占用，按独立番剧整理");
        root.id = anime_id;
        season = 1;
    }
    let own = root.id == anime_id;
    sqlx::query(
        "INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(anime_id) DO NOTHING",
    )
    .bind(anime_id)
    .bind(root.id)
    .bind((!own).then_some(root.name.as_str()))
    .bind((!own).then_some(root.name_cn.as_str()))
    .bind(if own { None } else { root.air_date.as_deref() })
    .bind(i64::from(season))
    .execute(db)
    .await?;
    if !own {
        tracing::info!(anime_id, root = root.id, season, "续作归入系列目录");
    }
    Ok(true)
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

/// 媒体库里有下载整理的文件或有订阅、但还没解析系列的番剧逐个解析（失败的下次再试）。返回新解析的数量。
pub async fn resolve_pending(db: &SqlitePool, bangumi: &Bangumi) -> AppResult<usize> {
    let ids: Vec<(i64,)> = sqlx::query_as(
        "SELECT a.id FROM anime a WHERE NOT EXISTS (SELECT 1 FROM anime_series sr WHERE sr.anime_id = a.id)
           AND (EXISTS (SELECT 1 FROM media_file m WHERE m.anime_id = a.id AND m.source = 'download')
                OR EXISTS (SELECT 1 FROM subscription s WHERE s.anime_id = a.id))
         ORDER BY a.air_date IS NULL, a.air_date",
    )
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

/// 扫描到 `<系列目录>/Season NN/` 下的文件时，按季数找到对应的那部番
pub async fn season_of_series(db: &SqlitePool, root_id: i64, season: i64) -> AppResult<Option<i64>> {
    let row: Option<(i64,)> = sqlx::query_as("SELECT anime_id FROM anime_series WHERE root_id = ? AND season = ? ORDER BY anime_id LIMIT 1")
        .bind(root_id)
        .bind(season)
        .fetch_optional(db)
        .await?;
    Ok(row.map(|(id,)| id))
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
        assert_eq!(season_of_series(&db, 1, 2).await.unwrap(), Some(2));

        // 关系缺失、但番名写了季数：季数以番名为准，并入已解析的同名第一季目录，目录名不带季数
        named(&db, 7, "進撃の巨人 The Final Season", "进击的巨人 第四季", "2020-12-07").await;
        cache(&db, "/v0/subjects/7/subjects", json!([])).await;
        resolve(&db, &bangumi, 7).await.unwrap();
        assert_eq!(
            folder(&db, 7).await.unwrap().unwrap().episode(lib, 2, "mkv"),
            Path::new("/lib/进击的巨人 (2013)/Season 04/进击的巨人 - S04E02.mkv")
        );
        named(&db, 10, "Other 2", "其他番 第二季", "2022-01-01").await;
        cache(&db, "/v0/subjects/10/subjects", json!([])).await;
        resolve(&db, &bangumi, 10).await.unwrap();
        assert_eq!(
            folder(&db, 10).await.unwrap().unwrap(),
            Folder {
                title: "其他番".into(),
                year: Some(2022),
                season: 2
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
                season: 1
            }
        );

        // 番名带季数的 OVA 不算一季：不并入系列，避免与正篇集号冲突
        cache(
            &db,
            "/v0/subjects/11",
            json!({"id": 11, "name": "其他番 第二季 OVA", "date": "2023-01-01", "platform": "OVA"}),
        )
        .await;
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
                season: 1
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
                season: 1
            }
        );
    }
}
