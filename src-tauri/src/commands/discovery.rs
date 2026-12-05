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
    let svc = SubscriptionService { db: &state.db };
    let mut subscription = svc.find_by_anime(id).await?;
    if let Some(view) = subscription.as_mut() {
        crate::commands::subscription::annotate(state, view, chrono::Utc::now());
    }
    // 已追的番顺带记下别名，供刷新时确认资源（早于别名功能追的番靠这里补上）
    if subscription.is_some() {
        if let Err(e) = svc.save_aliases(id, &detail.aliases).await {
            tracing::warn!(id, error = %e, "保存别名失败");
        }
    }
    Ok(AnimeDetailView { detail, subscription })
}
