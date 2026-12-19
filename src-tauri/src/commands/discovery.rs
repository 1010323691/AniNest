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
}

pub async fn get_anime(state: &Host, id: i64) -> AppResult<AnimeDetailView> {
    let detail = state.bangumi.detail(id).await?;
    let svc = SubscriptionService::live(state);
    let mut subscription = svc.find_by_anime(id).await?;
    if let Some(view) = subscription.as_mut() {
        crate::commands::subscription::annotate(state, view, chrono::Utc::now());
    }
    // 已追的番顺带记下别名，供刷新时确认资源（早于别名功能追的番靠这里补上）
    if subscription.is_some()
        && let Err(e) = svc.save_aliases(id, &detail.aliases).await
    {
        tracing::warn!(id, error = %e, "保存别名失败");
    }
    Ok(AnimeDetailView { detail, subscription })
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
