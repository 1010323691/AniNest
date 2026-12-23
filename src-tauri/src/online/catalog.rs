//! 番剧级播放目录：输入番剧 ID，列出可播放的剧集、本地可用状态与观看进度。
//!
//! - 章节来自 Bangumi（正片与特别篇分开查询，正片口径与订阅、放送统计一致）；章节缺失时用总集数、
//!   正式库文件与已有进度补出可选集，并标记 `needsLookup` 供界面触发资源站反查
//! - 目录按库记录提示本地版本，点播时再确认这一集的文件实际可读；排队与未完成任务、在线缓存都不算

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use chrono::{NaiveDate, Utc};
use serde::Serialize;

use crate::core::AppResult;
use crate::core::host::Host;
use crate::library::progress::{self, EpisodeKey, EpisodeKind, Progress};
use crate::models::anime::Episode;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayEpisode {
    /// 规范剧集键（`ep:12`、`ep:12.5`、`sp:1`）
    pub key: String,
    pub kind: EpisodeKind,
    /// 精确集号（不取整）
    pub number: f64,
    pub bgm_episode_id: Option<i64>,
    pub title: String,
    pub airdate: Option<String>,
    pub aired: bool,
    /// 正式库里未标记丢失的文件（多个版本时取最近入库的；界面可在媒体库里选其他版本）
    pub local_media_id: Option<i64>,
    pub local_versions: usize,
    pub progress: Option<Progress>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayCatalog {
    pub anime_id: i64,
    pub episodes: Vec<PlayEpisode>,
    /// Bangumi 章节获取成功
    pub chapters_ok: bool,
    /// 章节不全（空表、请求失败）：界面提供「补查剧集」
    pub needs_lookup: bool,
    /// 主按钮默认的一集：上次没看完的，否则下一集或第一集已播的
    pub resume_key: Option<String>,
    pub subscribed: bool,
    /// 章节等资料里最旧的抓取时间（Unix 秒）；什么都没有时为 0
    pub fetched_at: i64,
    /// 资料超过更新周期或不完整：界面先显示，再不带 `cacheFirst` 请求一次最新的
    pub stale: bool,
}

/// 更新目录资料时每项最多等这么久：官方超时（30 秒）后还来得及试一次备用源
const REFRESH_LIMIT: std::time::Duration = std::time::Duration::from_secs(65);

/// `cache_first`：先用本地资料（不论新旧），界面随后再请求一次最新的；为假时先更新过期的资料
pub async fn play_catalog(host: &Host, anime_id: i64, cache_first: bool) -> AppResult<PlayCatalog> {
    // 条目资料取不到时用数据库里的基本资料：开播日与总集数足够补出正片
    let known = crate::subscription::service::SubscriptionService::new(&host.db)
        .local_detail(anime_id)
        .await?
        .map(|d| d.base);
    let parts = host.bangumi.catalog_parts(anime_id, cache_first, known.is_none(), REFRESH_LIMIT).await;
    let (mains, specials) = (parts.mains, parts.specials);
    let summary = parts.summary.or(known);
    let today = Utc::now().date_naive();
    let anime_started = summary
        .as_ref()
        .and_then(|a| a.air_date.as_deref())
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .is_some_and(|d| d <= today);

    let mut list: BTreeMap<(u8, i64), PlayEpisode> = BTreeMap::new();
    let mut add = |kind: EpisodeKind, e: &Episode, number: f64| {
        let key = EpisodeKey::new(kind, number);
        let aired = match e.airdate.as_deref().and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) {
            Some(d) => d <= today,
            None => anime_started,
        };
        let title = if e.name_cn.trim().is_empty() { e.name.clone() } else { e.name_cn.clone() };
        list.insert(
            sort_key(kind, number),
            PlayEpisode {
                key: key.to_string(),
                kind,
                number: key.as_number(),
                bgm_episode_id: Some(e.id),
                title,
                airdate: e.airdate.clone(),
                aired,
                local_media_id: None,
                local_versions: 0,
                progress: None,
            },
        );
    };
    let chapters_ok = mains.as_ref().is_some_and(|m| !m.is_empty());
    for e in mains.as_deref().unwrap_or_default() {
        // 季内集号优先（续作按绝对集号排序的章节 `ep` 仍从 1 开始），与正式库、订阅的集号一致
        add(EpisodeKind::Ep, e, e.ep.unwrap_or(e.sort));
    }
    for e in &specials {
        add(EpisodeKind::Sp, e, e.sort);
    }
    // 章节缺失：按总集数补出正片
    if !chapters_ok {
        let eps = summary.as_ref().and_then(|a| a.eps).unwrap_or(0).clamp(0, 2000);
        for n in 1..=eps {
            list.entry(sort_key(EpisodeKind::Ep, n as f64)).or_insert_with(|| PlayEpisode {
                key: EpisodeKey::main(n).to_string(),
                kind: EpisodeKind::Ep,
                number: n as f64,
                bgm_episode_id: None,
                title: String::new(),
                airdate: None,
                aired: anime_started,
                local_media_id: None,
                local_versions: 0,
                progress: None,
            });
        }
    }

    // 目录只查索引，避免打开整季文件唤醒 NAS。实际点播由 local_media 复核。
    for (id, ep) in indexed_media(&host.db, anime_id).await? {
        let e = list.entry(sort_key(EpisodeKind::Ep, ep as f64)).or_insert_with(|| PlayEpisode {
            key: EpisodeKey::main(ep).to_string(),
            kind: EpisodeKind::Ep,
            number: ep as f64,
            bgm_episode_id: None,
            title: String::new(),
            airdate: None,
            aired: true,
            local_media_id: None,
            local_versions: 0,
            progress: None,
        });
        e.local_versions += 1;
        e.local_media_id.get_or_insert(id);
        // 有本地文件就一定已播出
        e.aired = true;
    }

    let progress: HashMap<String, Progress> = progress::of_anime(&host.db, anime_id).await?;
    for e in list.values_mut() {
        e.progress = progress.get(&e.key).cloned();
    }
    // 没有章节、也没有本地文件，但看过的集（例如在线看过、之后 Bangumi 改了章节）
    for (key, p) in &progress {
        if let Ok(k) = EpisodeKey::parse(key) {
            let sk = sort_key(k.kind, k.as_number());
            list.entry(sk).or_insert_with(|| PlayEpisode {
                key: key.clone(),
                kind: k.kind,
                number: k.as_number(),
                bgm_episode_id: None,
                title: String::new(),
                airdate: None,
                aired: true,
                local_media_id: None,
                local_versions: 0,
                progress: Some(p.clone()),
            });
        }
    }

    let episodes: Vec<PlayEpisode> = list.into_values().collect();
    let resume_key = resume_target(&episodes);
    let subscribed: Option<(i64,)> = sqlx::query_as("SELECT id FROM subscription WHERE anime_id = ? AND draft = 0")
        .bind(anime_id)
        .fetch_optional(&host.db)
        .await?;
    Ok(PlayCatalog {
        anime_id,
        needs_lookup: !chapters_ok,
        chapters_ok,
        resume_key,
        subscribed: subscribed.is_some(),
        episodes,
        fetched_at: parts.fetched_at,
        stale: parts.stale,
    })
}

/// 正片在前、特别篇在后；集号乘 1000 取整排序，12.5 排在 12 与 13 之间且与 12 区分
fn sort_key(kind: EpisodeKind, number: f64) -> (u8, i64) {
    let k = match kind {
        EpisodeKind::Ep => 0,
        EpisodeKind::Sp => 1,
    };
    (k, (number * 1000.0).round() as i64)
}

/// 主按钮：最近一次没看完的；否则最近看完那集的下一集；都没有时第一集已播的
fn resume_target(episodes: &[PlayEpisode]) -> Option<String> {
    let latest = episodes
        .iter()
        .filter_map(|e| e.progress.as_ref().filter(|p| p.finished || p.position > 0.).map(|p| (e, p)))
        .max_by(|a, b| a.1.updated_at.cmp(&b.1.updated_at));
    if let Some((e, p)) = latest {
        if !p.finished && p.position > 0.0 {
            return Some(e.key.clone());
        }
        if let Some(i) = episodes.iter().position(|x| x.key == e.key)
            && let Some(next) = episodes[i + 1..].iter().find(|x| x.kind == e.kind && x.aired)
        {
            return Some(next.key.clone());
        }
    }
    episodes
        .iter()
        .find(|e| e.kind == EpisodeKind::Ep && e.aired && !e.progress.as_ref().is_some_and(|p| p.finished))
        .or_else(|| episodes.iter().find(|e| e.aired))
        .map(|e| e.key.clone())
}

async fn indexed_media(db: &sqlx::SqlitePool, anime_id: i64) -> AppResult<Vec<(i64, i64)>> {
    Ok(sqlx::query_as(
        "SELECT id, episode FROM media_file WHERE anime_id = ? AND episode IS NOT NULL
        AND deleted = 0 AND missing = 0 ORDER BY added_at DESC, id DESC",
    )
    .bind(anime_id)
    .fetch_all(db)
    .await?)
}

fn readable_file(path: &str) -> bool {
    let path = crate::library::fsutil::long_path(&PathBuf::from(path));
    path.is_file() && std::fs::File::open(path).and_then(|f| f.metadata()).is_ok_and(|m| m.len() > 0)
}

/// 正式库里这一集现在能不能直接播放（点集、创建在线会话前都重新检查）：优先继续上次观看的版本，同进度再选最近入库的可读文件
pub async fn local_media(host: &Host, anime_id: i64, key: &EpisodeKey) -> AppResult<Option<i64>> {
    let Some(ep) = key.main_episode() else { return Ok(None) };
    let files: Vec<(i64, String)> = sqlx::query_as(
        "SELECT m.id, m.path FROM media_file m LEFT JOIN playback_history h ON h.media_file_id = m.id
            WHERE m.anime_id = ? AND m.episode = ? AND m.deleted = 0
            ORDER BY COALESCE(h.marked_at, h.updated_at) DESC, m.added_at DESC, m.id DESC",
    )
    .bind(anime_id)
    .bind(ep)
    .fetch_all(&host.db)
    .await?;
    let (hit, gone) = tokio::task::spawn_blocking(move || {
        let mut gone = Vec::new();
        for (id, path) in files {
            if readable_file(&path) {
                return (Some(id), gone);
            }
            gone.push(id);
        }
        (None, gone)
    })
    .await
    .map_err(|e| crate::core::AppError::Platform(format!("检查本地文件失败：{e}")))?;
    // 点击后才发现文件已被删除：更新库状态，下次不再当作本地命中
    for id in gone {
        sqlx::query("UPDATE media_file SET missing = 1 WHERE id = ?").bind(id).execute(&host.db).await?;
    }
    if let Some(id) = hit {
        // 上次播放的版本可能已经从库中删除。只给命中的文件接续较新的剧集记录，保留更新的手动标记。
        let mut conn = host.db.acquire().await?;
        progress::attach_to_media(&mut conn, Some(id)).await?;
        sqlx::query("UPDATE media_file SET missing=0 WHERE id=? AND missing=1")
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(hit)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn two_local_versions() -> (tempfile::TempDir, Host) {
        let tmp = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(tmp.path()).await;
        let lib = crate::library::service::Library { db: &host.db };
        sqlx::query("INSERT INTO anime(id,name,name_cn) VALUES (1,'A','A')")
            .execute(&host.db)
            .await
            .unwrap();
        for name in ["old.mp4", "new.mp4"] {
            let path = tmp.path().join(name);
            std::fs::write(&path, b"x").unwrap();
            lib.register(Some(1), "A", Some(1), &path, 1, "scan", None).await.unwrap();
        }
        (tmp, host)
    }

    #[tokio::test]
    async fn local_target_keeps_progress_after_watched_version_is_deleted() {
        let (_tmp, host) = two_local_versions().await;
        let lib = crate::library::service::Library { db: &host.db };
        lib.save_progress(1, 164., Some(1400.), false).await.unwrap();
        lib.forget(1).await.unwrap();
        let key = EpisodeKey::main(1);
        assert_eq!(local_media(&host, 1, &key).await.unwrap(), Some(2));
        assert_eq!(lib.file(2).await.unwrap().position, Some(164.));
    }

    #[tokio::test]
    async fn local_target_resumes_the_last_version_and_recovers_when_offline() {
        let (tmp, host) = two_local_versions().await;
        let lib = crate::library::service::Library { db: &host.db };
        let key = EpisodeKey::main(1);
        assert_eq!(local_media(&host, 1, &key).await.unwrap(), Some(2));
        lib.save_progress(1, 164., Some(1400.), false).await.unwrap();
        assert_eq!(local_media(&host, 1, &key).await.unwrap(), Some(1));
        assert_eq!(lib.file(1).await.unwrap().position, Some(164.));
        std::fs::remove_file(tmp.path().join("old.mp4")).unwrap();
        assert_eq!(local_media(&host, 1, &key).await.unwrap(), Some(2));
        assert_eq!(lib.file(2).await.unwrap().position, Some(164.));
        lib.set_watched(&[2], false, true).await.unwrap();
        assert_eq!(local_media(&host, 1, &key).await.unwrap(), Some(2));
        assert_eq!(lib.file(2).await.unwrap().position, None);
    }

    #[tokio::test]
    async fn catalog_uses_index_and_playback_rechecks_only_requested_episode() {
        let tmp = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(tmp.path()).await;
        sqlx::raw_sql(
            "INSERT INTO anime(id,name,name_cn) VALUES (1,'A','A');
            INSERT INTO media_file(id,anime_id,title,episode,path,size,source,missing,deleted) VALUES
            (1,1,'A',1,'offline/1.mp4',1,'import',0,0),
            (2,1,'A',1,'offline/1b.mp4',1,'import',0,0),
            (3,1,'A',2,'offline/2.mp4',1,'import',0,0),
            (4,1,'A',3,'offline/3.mp4',1,'import',1,0),
            (5,1,'A',4,'offline/4.mp4',1,'import',0,1)",
        )
        .execute(&host.db)
        .await
        .unwrap();
        assert_eq!(indexed_media(&host.db, 1).await.unwrap(), [(3, 2), (2, 1), (1, 1)]);
        assert_eq!(local_media(&host, 1, &EpisodeKey::main(1)).await.unwrap(), None);
        assert_eq!(indexed_media(&host.db, 1).await.unwrap(), [(3, 2)]);
    }

    fn ep(key: &str, aired: bool, progress: Option<(f64, bool, &str)>) -> PlayEpisode {
        let k = EpisodeKey::parse(key).unwrap();
        PlayEpisode {
            key: key.into(),
            kind: k.kind,
            number: k.as_number(),
            bgm_episode_id: None,
            title: String::new(),
            airdate: None,
            aired,
            local_media_id: None,
            local_versions: 0,
            progress: progress.map(|(position, finished, at)| Progress {
                position,
                duration: Some(1400.0),
                finished,
                updated_at: at.into(),
            }),
        }
    }

    #[test]
    fn resume_prefers_unfinished_then_next_then_first_aired() {
        let reset = vec![ep("ep:1", true, Some((0., false, "2026-01-02"))), ep("ep:2", true, None)];
        assert_eq!(resume_target(&reset).as_deref(), Some("ep:1"));
        let list = vec![ep("ep:1", true, None), ep("ep:2", true, None), ep("ep:3", false, None)];
        assert_eq!(resume_target(&list).as_deref(), Some("ep:1"));
        let list = vec![
            ep("ep:1", true, Some((0.0, true, "2026-01-01"))),
            ep("ep:2", true, None),
            ep("ep:3", false, None),
        ];
        assert_eq!(resume_target(&list).as_deref(), Some("ep:2"));
        let list = vec![
            ep("ep:1", true, Some((0.0, true, "2026-01-02"))),
            ep("ep:2", true, Some((300.0, false, "2026-01-03"))),
            ep("ep:3", true, None),
        ];
        assert_eq!(resume_target(&list).as_deref(), Some("ep:2"));
    }

    #[test]
    fn fractional_and_special_episodes_sort_apart() {
        assert!(sort_key(EpisodeKind::Ep, 12.0) < sort_key(EpisodeKind::Ep, 12.5));
        assert!(sort_key(EpisodeKind::Ep, 12.5) < sort_key(EpisodeKind::Ep, 13.0));
        assert!(sort_key(EpisodeKind::Ep, 99.0) < sort_key(EpisodeKind::Sp, 1.0));
        assert_ne!(sort_key(EpisodeKind::Ep, 1.0), sort_key(EpisodeKind::Sp, 1.0));
    }
}
