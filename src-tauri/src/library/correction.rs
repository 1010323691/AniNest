//! 只读检查上一季目录里的越界单集：修复前，第一季订阅可能把续作按系列集数发布的资源当成第一季的集整理入库。
//! 这里只列出原归属、建议归属与目标路径，不移动文件，由用户手动处理。

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sqlx::{FromRow, SqlitePool};

use super::fsutil::ext_of;
use super::series::{self, Folder};
use crate::core::AppResult;
use crate::models::anime::AnimeSummary;
use crate::providers::{bangumi::Bangumi, release_parser::parse_title};
use crate::subscription::matching::{TitleMatch, same_series, season_number, title_matches};
use crate::subscription::numbering::Numbering;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CorrectionPreview {
    media_id: i64,
    old_title: String,
    old_episode: i64,
    old_path: PathBuf,
    target: Option<CorrectionTarget>,
    /// `matched`：Bangumi 续作编号与资源标题都吻合；`unverified`：只有编号吻合；`insufficient`：找不到唯一续作
    status: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CorrectionTarget {
    anime_id: i64,
    title: String,
    episode: i64,
    path: PathBuf,
}

#[derive(FromRow)]
struct Suspect {
    id: i64,
    anime_id: i64,
    title: String,
    episode: i64,
    path: String,
    task_title: Option<String>,
    release_title: Option<String>,
}

/// 上一季正篇集数、续作条目、续作偏移、续作集数
type Sequel = (i64, AnimeSummary, i64, i64);

/// `folder` 是续作在媒体库中的位置：与上一季同一个系列目录，季数加一
fn target_for(row: &Suspect, (_, sequel, offset, total): &Sequel, folder: &Folder, root: &Path) -> Option<CorrectionTarget> {
    let episode = row.episode.checked_sub(*offset)?;
    if !(1..=*total).contains(&episode) {
        return None;
    }
    let title = sequel.display_name().to_owned();
    let path = folder.episode(root, u32::try_from(episode).ok()?, &ext_of(Path::new(&row.path))?);
    Some(CorrectionTarget {
        anime_id: sequel.id,
        title,
        episode,
        path,
    })
}

/// 下载时的资源标题能唯一解释为续作的这一集
fn proves_title(row: &Suspect, (_, sequel, offset, total): &Sequel, episode: i64) -> bool {
    let names = [sequel.name.as_str(), sequel.name_cn.as_str()];
    let season = names.iter().find_map(|n| season_number(n));
    let matches = |title: &str| {
        let p = parse_title(title);
        let name = p.title.as_deref().unwrap_or_default();
        let [relative, absolute] = Numbering {
            offset: Some(*offset),
            total: Some(*total),
            season,
        }
        .interpretations(&p);
        let exact = |r: crate::subscription::numbering::EpisodeRange| r.first == episode && r.last == episode;
        if p.is_batch {
            return false;
        }
        match p.season {
            Some(explicit) => season == Some(explicit) && same_series(name, &names) && relative.is_some_and(exact),
            None => (same_series(name, &names) || title_matches(name, &names) == TitleMatch::Exact) && relative.is_none() && absolute.is_some_and(exact),
        }
    };
    row.task_title.as_deref().is_some_and(matches) && row.release_title.as_deref().is_none_or(matches)
}

pub async fn audit(db: &SqlitePool, root: &Path, bangumi: &Bangumi) -> AppResult<Vec<CorrectionPreview>> {
    let suspects: Vec<Suspect> = sqlx::query_as(
        "SELECT m.id, m.anime_id, m.title, m.episode, m.path, t.title AS task_title, r.title AS release_title
         FROM media_file m JOIN anime a ON a.id = m.anime_id LEFT JOIN download_task t ON t.id = m.task_id
         LEFT JOIN release r ON r.id = t.release_id
         WHERE m.source = 'download' AND m.missing = 0 AND m.episode > a.eps AND a.eps > 0 ORDER BY m.anime_id, m.episode, m.id",
    )
    .fetch_all(db)
    .await?;
    let mut sequels: HashMap<i64, Option<(Sequel, Folder)>> = HashMap::new();
    let mut previews = Vec::new();
    for row in suspects {
        let sequel = match sequels.entry(row.anime_id) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let sequel = bangumi.audit_sequel(row.anime_id).await.unwrap_or_default();
                if let Err(e) = series::resolve(db, bangumi, row.anime_id).await {
                    tracing::warn!(id = row.anime_id, error = %e, "解析番剧所属系列失败");
                }
                let folder = series::folder(db, row.anime_id).await?.filter(|f| !f.is_specials()).map(|f| Folder {
                    season: f.season + 1,
                    offset: 0,
                    ..f
                });
                e.insert(sequel.zip(folder))
            }
        }
        .as_ref();
        // Bangumi 正篇本身就有这么多集（条目集数登记偏少）：不是越界
        if sequel.is_some_and(|(s, _)| row.episode <= s.0) {
            continue;
        }
        let target = sequel.and_then(|(s, folder)| target_for(&row, s, folder, root));
        let sequel = sequel.map(|(s, _)| s);
        let status = match (sequel, &target) {
            (Some(s), Some(t)) if proves_title(&row, s, t.episode) => "matched",
            (_, Some(_)) => "unverified",
            _ => "insufficient",
        };
        previews.push(CorrectionPreview {
            media_id: row.id,
            old_title: row.title,
            old_episode: row.episode,
            old_path: row.path.into(),
            target,
            status,
        });
    }
    Ok(previews)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database;
    use crate::library::service::Library;
    use crate::providers::bangumi::tests::{cache, chapters, subject};
    use crate::providers::http::Http;
    use serde_json::json;
    use std::sync::Arc;

    #[tokio::test]
    async fn lists_out_of_range_episodes_with_sequel_target_without_touching_files() {
        let tmp = tempfile::tempdir().unwrap();
        let db = database::connect(&tmp.path().join("test.db")).await.unwrap();
        let root = tmp.path().join("library");
        let path = root.join("Show/Season 01/Show - S01E38.mkv");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "video").unwrap();
        sqlx::query("INSERT INTO anime(id, name, eps) VALUES(400602, 'Show', 28)")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO download_task(id, anime_id, episode, title, torrent_url, tag, save_path, state, organized)
            VALUES(1, 400602, 38, '[G] Show [38]', 'magnet:?x', 't', '/d', 'seeding', 1)",
        )
        .execute(&db)
        .await
        .unwrap();
        let library = Library { db: &db };
        library.register(Some(400602), "Show", Some(38), &path, 5, "download", Some(1)).await.unwrap();
        library
            .register(Some(400602), "Show", Some(3), &path.with_file_name("Show - S01E03.mkv"), 5, "download", None)
            .await
            .unwrap();

        subject(&db, 400602, "Show", "2023-09-29", 28).await;
        subject(&db, 515759, "Show Season 2", "2026-01-16", 10).await;
        chapters(&db, 400602, 28, 0, "2023-09-29").await;
        chapters(&db, 515759, 10, 28, "2026-01-16").await;
        cache(&db, "/v0/subjects/400602/subjects", json!([{"id":515759,"type":2,"relation":"续集"}])).await;
        cache(&db, "/v0/subjects/515759/subjects", json!([{"id":400602,"type":2,"relation":"前传"}])).await;
        let bangumi = Bangumi::new(Arc::new(Http::new(&Default::default(), db.clone()).unwrap()));

        let review = audit(&db, &root, &bangumi).await.unwrap();
        assert_eq!(review.len(), 1);
        assert_eq!(review[0].status, "matched");
        let target = review[0].target.as_ref().unwrap();
        assert_eq!((target.anime_id, target.episode), (515759, 10));
        assert_eq!(target.path, root.join("Show/Season 02/Show - S02E10.mkv"), "续作放进同一个系列目录");
        assert!(path.exists(), "只读检查不移动文件");

        sqlx::query("UPDATE download_task SET title = '[G] Other [38]'").execute(&db).await.unwrap();
        assert_eq!(audit(&db, &root, &bangumi).await.unwrap()[0].status, "unverified");
    }
}
