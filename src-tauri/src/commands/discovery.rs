use crate::core::AppResult;
use crate::core::host::Host;
use crate::models::anime::{AnimeDetail, AnimeSummary, CalendarDay, Page};
use crate::providers::bangumi::{Cached, Fetch, ListProgress};
use crate::subscription::service::{SubscriptionService, SubscriptionView};
use serde::Serialize;

fn fetch_mode(refresh: Option<bool>, force: Option<bool>) -> Fetch {
    match (force.unwrap_or(false), refresh.unwrap_or(false)) {
        (true, _) => Fetch::Force,
        (false, true) => Fetch::Refresh,
        (false, false) => Fetch::Cached,
    }
}

/// 放送日历：默认先返回缓存（不论新旧）；`refresh` 为真且缓存超过更新周期时才请求 Bangumi；
/// `force`（手动更新）在缓存超过 5 分钟时就请求
pub async fn get_calendar(state: &Host, refresh: Option<bool>, force: Option<bool>) -> AppResult<Cached<Vec<CalendarDay>>> {
    state.bangumi.calendar(fetch_mode(refresh, force)).await
}

/// 季度番剧列表，缓存规则同 [`get_calendar`]
pub async fn get_season(state: &Host, year: u16, season: u8, refresh: Option<bool>, force: Option<bool>) -> AppResult<Cached<Vec<AnimeSummary>>> {
    state.bangumi.season(year, season, fetch_mode(refresh, force)).await
}

/// 列表获取进度：键为 `calendar` 或 `season:<年>-<季>`；不在获取中时为空
pub async fn get_list_progress(state: &Host, key: String) -> AppResult<Option<ListProgress>> {
    Ok(state.bangumi.progress(&key))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceStatus {
    /// 官方 Bangumi 接口最近连不上（之后还没连通过）
    pub official_unreachable: bool,
}

/// 数据源状态：只读本机记录，不发请求
pub async fn get_source_status(state: &Host) -> AppResult<SourceStatus> {
    Ok(SourceStatus {
        official_unreachable: state.bangumi.official_unreachable(),
    })
}

/// 试连一次官方 Bangumi 并更新连通状态（「连不上」弹窗点「确定」时）
pub async fn probe_source(state: &Host) -> AppResult<SourceStatus> {
    Ok(SourceStatus {
        official_unreachable: state.bangumi.probe_official().await,
    })
}

pub async fn search_anime(state: &Host, keyword: String, offset: Option<i64>) -> AppResult<Page<AnimeSummary>> {
    let web = state.settings.read().await.network.bangumi_web;
    state.bangumi.search(&keyword, offset.unwrap_or(0), web).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimeDetailView {
    #[serde(flatten)]
    pub detail: AnimeDetail,
    pub subscription: Option<SubscriptionView>,
    /// 资料的抓取时间（Unix 秒）；只有数据库里的基本资料时为 0
    pub fetched_at: i64,
    /// 资料超过更新周期或不完整：界面先显示，再不带 `cacheFirst` 请求一次最新的
    pub stale: bool,
}

/// 番剧详情。`cache_first` 为真时先用本地资料（缓存不论新旧，其次是数据库里的基本资料），都没有才请求 Bangumi：
/// Bangumi 连不上时，追过、入过库的番照样立即打开。不传时先更新过期的资料再返回（旧版客户端的行为）
pub async fn get_anime(state: &Host, id: i64, cache_first: Option<bool>) -> AppResult<AnimeDetailView> {
    let svc = SubscriptionService::live(state);
    let local = || async {
        let detail = svc.local_detail(id).await?.map(|mut detail| {
            state.bangumi.data.annotate(std::slice::from_mut(&mut detail.base));
            Cached {
                data: detail,
                fetched_at: 0,
                stale: true,
            }
        });
        AppResult::Ok(detail)
    };
    let cached = if cache_first.unwrap_or(false) {
        match state.bangumi.detail_cached(id).await {
            Some(hit) => hit,
            None => match local().await? {
                Some(hit) => hit,
                None => state.bangumi.detail_first(id).await?,
            },
        }
    } else {
        match state.bangumi.detail_entry(id).await {
            Ok(fresh) => fresh,
            Err(e) => local().await?.ok_or(e)?,
        }
    };
    let Cached {
        data: detail,
        fetched_at,
        stale,
    } = cached;
    let mut subscription = svc.find_by_anime(id).await?;
    if let Some(view) = subscription.as_mut() {
        crate::commands::subscription::annotate(state, view, chrono::Utc::now());
    }
    // 已追的番顺带记下别名，供刷新时确认资源（早于别名功能追的番靠这里补上）；基本资料里没有别名，不能拿去覆盖
    if subscription.is_some()
        && fetched_at > 0
        && let Err(e) = svc.save_aliases(id, &detail.aliases).await
    {
        tracing::warn!(id, error = %e, "保存别名失败");
    }
    Ok(AnimeDetailView {
        detail,
        subscription,
        fetched_at,
        stale,
    })
}

/// 一部番的资料访问到哪一步、上次为什么失败：只读本机记录，不发请求
pub async fn get_anime_fetch_status(state: &Host, id: i64) -> AppResult<Option<crate::providers::bangumi::FetchStatus>> {
    Ok(state.bangumi.fetch_status(id))
}

/// 用户在详情页点「重试」：忘掉这部番刚失败过的记录，界面随后重新请求
pub async fn retry_anime_fetch(state: &Host, id: i64) -> AppResult<()> {
    state.bangumi.forget_failures(id);
    Ok(())
}

/// 头图要横幅的一部番：Bangumi ID 与开播日（找 bangumi-data 里的 MAL ID 用）
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BannerTarget {
    pub id: i64,
    #[serde(default)]
    pub air_date: Option<String>,
}

/// 头图横幅的查询结果：`available` 为假表示 AniList 连不上（且没有缓存），头图不顺延、直接用封面
#[derive(Serialize)]
pub struct Banners {
    pub available: bool,
    /// 键为 Bangumi ID；没有横幅的不在里面
    pub banners: std::collections::HashMap<i64, String>,
}

/// 手机发现页头图的横幅图（来自 AniList，按 bangumi-data 的 MAL ID 对应）
pub async fn get_banners(state: &Host, anime: Vec<BannerTarget>) -> AppResult<Banners> {
    let mut by_mal = Vec::new();
    for a in anime.iter().take(crate::providers::anilist::MAX_IDS) {
        if let Some(mal) = state.bangumi.data.mal_id(a.id, a.air_date.as_deref()).await {
            by_mal.push((a.id, mal));
        }
    }
    let mal_ids: Vec<u64> = by_mal.iter().map(|(_, m)| *m).collect();
    let Some(found) = crate::providers::anilist::banners(&state.http, &mal_ids).await else {
        return Ok(Banners {
            available: false,
            banners: Default::default(),
        });
    };
    let banners = by_mal.into_iter().filter_map(|(id, mal)| Some((id, found.get(&mal)?.clone()))).collect();
    Ok(Banners { available: true, banners })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 没有任何 Bangumi 缓存、只有入库时记下的基本资料：详情页与播放目录照样能打开，且不联网
    #[tokio::test]
    async fn known_anime_opens_without_bangumi() {
        let tmp = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(tmp.path()).await;
        // 代理指向无服务的端口：真的联网就会失败
        let network = crate::config::NetworkSettings {
            proxy_url: "http://127.0.0.1:1".into(),
            ..Default::default()
        };
        host.http.install(crate::providers::http::Http::prepare(&network).unwrap());
        sqlx::query(
            "INSERT INTO anime (id, name, name_cn, cover, air_date, eps, aliases) VALUES (1, 'A', '甲', 'https://x.invalid/a.jpg', '2020-01-01', 12, '别名')",
        )
        .execute(&host.db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO subscription (anime_id, keyword) VALUES (1, '甲')")
            .execute(&host.db)
            .await
            .unwrap();

        let view = get_anime(&host, 1, Some(true)).await.unwrap();
        assert_eq!((view.detail.base.name_cn.as_str(), view.detail.base.eps), ("甲", Some(12)));
        assert!(view.stale && view.fetched_at == 0 && view.subscription.is_some());
        let aliases: String = sqlx::query_scalar("SELECT aliases FROM anime WHERE id = 1").fetch_one(&host.db).await.unwrap();
        assert_eq!(aliases, "别名", "基本资料不带别名，不能清空已记下的");
        // 更新失败也退回基本资料，不报错
        assert!(get_anime(&host, 1, None).await.unwrap().stale);

        let started = std::time::Instant::now();
        let catalog = crate::online::catalog::play_catalog(&host, 1, true).await.unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "本地有资料就不等网络");
        assert!(catalog.stale && !catalog.chapters_ok);
        assert_eq!(catalog.episodes.len(), 12, "按总集数补出正片");

        // 本地完全没有这部番：如实报错
        assert!(get_anime(&host, 2, Some(true)).await.is_err());
    }
}
