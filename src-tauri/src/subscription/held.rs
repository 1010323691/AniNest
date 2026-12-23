//! 待确认的下载：从账号同步来的追番在资源库模式下先不自动下载，列出要占多少空间，
//! 由用户导入已有文件或开始下载。每集大小只能估算，界面都写「约」。

use std::collections::{BTreeSet, HashMap};

use serde::Serialize;
use sqlx::SqlitePool;

use super::service::{SubscriptionService, SubscriptionView, aired_count, format_episode_set, missing_episodes};
use crate::config::{OrganizeMode, Settings};
use crate::core::AppResult;
use crate::core::host::Host;
use crate::core::policy;
use crate::library::{fsutil, progress};

const MIB: i64 = 1 << 20;
/// 小于这么大的不是正片，不参与估算
const MIN_EPISODE: i64 = 20 * MIB;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldItem {
    pub id: i64,
    pub anime_id: i64,
    pub name: String,
    pub cover: Option<String>,
    /// 已播出、还没有的集数；推算不出播了几集时为空
    pub episodes: Option<usize>,
    /// 其中没看过的
    pub unwatched: Option<usize>,
    /// 估算的每集大小（字节）
    pub episode_size: i64,
    /// 长番要先在番剧页选下载范围
    pub needs_range: bool,
    /// 其他设备上用了自定义 RSS，地址没有同步，要在这台设备上重新填
    pub custom_feed: bool,
    /// 按这台设备现在的范围（含略过的已看集）不缺集
    #[serde(skip)]
    pub complete: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldDownloads {
    pub items: Vec<HeldItem>,
    pub storage_ready: bool,
    /// 下载目录所在磁盘的可用空间（字节），查不到时为空
    pub download_free: Option<u64>,
    /// 媒体库在另一块磁盘时，那块磁盘的可用空间
    pub library_free: Option<u64>,
    /// 媒体库与下载目录同盘、但整理时复制一份：要占两倍
    pub doubled: bool,
}

pub async fn plan(host: &Host) -> AppResult<HeldDownloads> {
    let settings = host.settings.read().await.clone();
    let empty = HeldDownloads {
        items: Vec::new(),
        storage_ready: host.gate.open(),
        download_free: None,
        library_free: None,
        doubled: false,
    };
    // 在线追番模式不下载，不提示
    if settings.general.watch_mode == crate::config::WatchMode::Online {
        return Ok(empty);
    }
    let held: Vec<i64> = sqlx::query_scalar("SELECT id FROM subscription WHERE download_hold = 1 AND draft = 0 AND status = 'active'")
        .fetch_all(&host.db)
        .await?;
    if held.is_empty() {
        return Ok(empty);
    }
    let mut views: Vec<SubscriptionView> = SubscriptionService::live(host)
        .list()
        .await?
        .into_iter()
        .filter(|v| held.contains(&v.subscription.id))
        .collect();
    let sizes = Sizes::load(&host.db).await?;
    let feeds = custom_feeds(&host.db).await?;
    let now = chrono::Utc::now();
    let mut items = Vec::with_capacity(views.len());
    for v in &mut views {
        host.bangumi.data.annotate(std::slice::from_mut(&mut v.anime));
        let have: BTreeSet<i64> = v.selected_episodes.iter().chain(&v.downloaded_episodes).copied().collect();
        let aired = aired_count(&v.anime, now);
        let complete = aired.is_some_and(|aired| missing_episodes(&v.subscription, aired, &have).is_empty());
        // 之前略过的已看集也列出来：选「全部下载」时会一起下
        let mut whole = v.subscription.clone();
        whole.local_skipped.clear();
        let missing = aired.map(|aired| missing_episodes(&whole, aired, &have));
        let watched = progress::watched_main_episodes(&host.db, v.anime.id).await?;
        items.push(HeldItem {
            id: v.subscription.id,
            anime_id: v.anime.id,
            name: v.anime.display_name().to_owned(),
            cover: v.anime.cover.clone(),
            episodes: missing.as_ref().map(Vec::len),
            unwatched: missing.as_ref().map(|m| m.iter().filter(|e| !watched.contains(e)).count()),
            episode_size: sizes.of(v, &settings),
            needs_range: !policy::range_allows_auto(v.subscription.range_confirmed, v.anime.eps),
            custom_feed: v.subscription.custom_feed_url.is_none() && feeds.contains(&v.anime.id),
            complete,
        });
    }
    let storage = settings.storage;
    let (download_free, library_free, doubled) = tokio::task::spawn_blocking(move || {
        let same = fsutil::same_volume(&storage.download_dir, &storage.library_dir);
        (
            fsutil::free_space(&storage.download_dir),
            if same { None } else { fsutil::free_space(&storage.library_dir) },
            same && storage.organize_mode == OrganizeMode::Copy,
        )
    })
    .await
    .unwrap_or_default();
    Ok(HeldDownloads {
        items,
        download_free,
        library_free,
        doubled,
        ..empty
    })
}

/// 云端标着「用过自定义 RSS」的番
async fn custom_feeds(db: &SqlitePool) -> AppResult<BTreeSet<i64>> {
    let ids: Vec<i64> =
        sqlx::query_scalar("SELECT subject_id FROM cloud_sync_item WHERE kind = 'follow' AND json_valid(remote) AND json_extract(remote, '$.customFeed') = 1")
            .fetch_all(db)
            .await?;
    Ok(ids.into_iter().collect())
}

/// 估算每集大小的依据，越靠前越准：这部番搜到的单集资源 → 本机同清晰度的文件 → 经验值
struct Sizes {
    /// （追番，清晰度）→ 单集资源大小的中位数
    releases: HashMap<(i64, String), i64>,
    /// 本机已下载的单集资源，按清晰度取中位数
    local: HashMap<String, i64>,
}

impl Sizes {
    async fn load(db: &SqlitePool) -> AppResult<Self> {
        let rows: Vec<(i64, String, i64, bool)> = sqlx::query_as(
            "SELECT r.subscription_id, r.resolution, r.size, EXISTS (SELECT 1 FROM download_task t WHERE t.release_id = r.id AND t.completed_at IS NOT NULL)
             FROM release r JOIN subscription s ON s.id = r.subscription_id
             WHERE r.is_batch = 0 AND r.episode IS NOT NULL AND r.resolution IS NOT NULL AND r.size >= ?",
        )
        .bind(MIN_EPISODE)
        .fetch_all(db)
        .await?;
        let mut releases: HashMap<(i64, String), Vec<i64>> = HashMap::new();
        let mut local: HashMap<String, Vec<i64>> = HashMap::new();
        for (sub, resolution, size, downloaded) in rows {
            if downloaded {
                local.entry(resolution.clone()).or_default().push(size);
            }
            releases.entry((sub, resolution)).or_default().push(size);
        }
        Ok(Self {
            releases: releases.into_iter().map(|(k, v)| (k, median(v))).collect(),
            local: local.into_iter().map(|(k, v)| (k, median(v))).collect(),
        })
    }

    fn of(&self, v: &SubscriptionView, settings: &Settings) -> i64 {
        let preferred = settings.subscription.preferred_resolution.as_str().unwrap_or("1080p");
        let resolution = v.subscription.resolution.as_deref().filter(|r| *r != "any").unwrap_or(preferred);
        if let Some(size) = self.releases.get(&(v.subscription.id, resolution.to_owned())) {
            return *size;
        }
        // 只有一集的多半是剧场版，按四集长度算；没有搜到资源前没有更好的依据
        let length = if v.anime.eps == Some(1) { 4 } else { 1 };
        length * self.local.get(resolution).copied().unwrap_or_else(|| typical(resolution))
    }
}

/// 没有任何参考时的每集大小
fn typical(resolution: &str) -> i64 {
    match resolution {
        "2160p" => 2048 * MIB,
        "720p" => 350 * MIB,
        _ => 700 * MIB,
    }
}

fn median(mut v: Vec<i64>) -> i64 {
    v.sort_unstable();
    v[v.len() / 2]
}

/// 导入或匹配到本地文件之后：已播出的集都齐了的番不用再确认，之后的新集照常自动下载。返回有没有放开的
pub async fn release_complete(host: &Host, anime_ids: &[i64]) -> AppResult<bool> {
    let done: Vec<i64> = plan(host)
        .await?
        .items
        .iter()
        .filter(|i| i.complete && !i.needs_range && anime_ids.contains(&i.anime_id))
        .map(|i| i.id)
        .collect();
    Ok(!release(&host.db, &done, Scope::Keep).await?.is_empty())
}

/// 放开自动下载时，已看过的集怎么办
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scope {
    /// 全部下载，包括之前略过的
    All,
    /// 现在已看过的集在这台设备上略过
    Unwatched,
    /// 沿用之前的选择
    Keep,
}

/// 放开所选追番的自动下载，返回实际放开的
pub async fn release(db: &SqlitePool, ids: &[i64], scope: Scope) -> AppResult<Vec<i64>> {
    let mut released = Vec::new();
    for &id in ids {
        let anime: Option<i64> = sqlx::query_scalar("SELECT anime_id FROM subscription WHERE id = ? AND download_hold = 1 AND draft = 0")
            .bind(id)
            .fetch_optional(db)
            .await?;
        let Some(anime) = anime else { continue };
        let skipped = match scope {
            Scope::All => Some(String::new()),
            Scope::Unwatched => Some(format_episode_set(&progress::watched_main_episodes(db, anime).await?)),
            Scope::Keep => None,
        };
        sqlx::query("UPDATE subscription SET download_hold = 0, local_skipped = COALESCE(?, local_skipped) WHERE id = ?")
            .bind(skipped)
            .bind(id)
            .execute(db)
            .await?;
        released.push(id);
    }
    Ok(released)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn importing_every_aired_episode_confirms_the_show() {
        let dir = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(dir.path()).await;
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, eps, air_date) VALUES (1, 'a', 2, '2020-01-01'), (2, 'b', 2, '2020-01-01');
             INSERT INTO subscription (anime_id, keyword, download_hold) VALUES (1, 'a', 1), (2, 'b', 1);
             INSERT INTO media_file (anime_id, title, episode, path, size, source) VALUES (1, 'a', 1, '/a1', 1, 'import'), (1, 'a', 2, '/a2', 1, 'import'), (2, 'b', 1, '/b1', 1, 'import');",
        )
        .execute(&host.db)
        .await
        .unwrap();
        assert!(!release_complete(&host, &[]).await.unwrap(), "只看这次导入的番");
        assert!(release_complete(&host, &[1, 2]).await.unwrap());
        let left: Vec<_> = plan(&host).await.unwrap().items.iter().map(|i| (i.anime_id, i.episodes)).collect();
        assert_eq!(left, [(2, Some(1))], "还缺集的仍要确认");
    }

    #[tokio::test]
    async fn sizes_prefer_own_releases_then_local_files_then_typical() {
        let dir = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(dir.path()).await;
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, eps) VALUES (1, 'a', 12), (2, 'b', 12), (3, '剧场版', 1), (4, 'd', 12);
             INSERT INTO subscription (id, anime_id, keyword, resolution) VALUES (1, 1, 'a', NULL), (2, 2, 'b', NULL), (3, 3, 'c', NULL), (4, 4, 'd', '720p');",
        )
        .execute(&host.db)
        .await
        .unwrap();
        // 1 号番搜到三个单集和一个合集：取单集的中位数，合集与过小的不算
        for (i, (size, batch)) in [(300, false), (500, false), (900, false), (6000, true), (3, false)].into_iter().enumerate() {
            sqlx::query(
                "INSERT INTO release (subscription_id, guid, title, torrent_url, resolution, episode, size, is_batch) VALUES (1, ?, 't', '', '1080p', 1, ?, ?)",
            )
            .bind(i.to_string())
            .bind(size * MIB)
            .bind(batch)
            .execute(&host.db)
            .await
            .unwrap();
        }
        let settings = Settings::default();
        let views = SubscriptionService::live(&host).list().await.unwrap();
        let of = |sizes: &Sizes, id: i64| sizes.of(views.iter().find(|v| v.subscription.id == id).unwrap(), &settings) / MIB;
        let sizes = Sizes::load(&host.db).await.unwrap();
        assert_eq!([1, 2, 3, 4].map(|id| of(&sizes, id)), [500, 700, 2800, 350]);

        // 本机下载过同清晰度的：没搜到资源的番按它估算
        sqlx::raw_sql("INSERT INTO download_task (release_id, title, torrent_url, tag, save_path, completed_at) SELECT id, 't', '', 'x', '', '2026-01-01' FROM release WHERE guid = '2'")
            .execute(&host.db)
            .await
            .unwrap();
        let sizes = Sizes::load(&host.db).await.unwrap();
        assert_eq!([1, 2, 3, 4].map(|id| of(&sizes, id)), [500, 900, 3600, 350]);
    }
}
