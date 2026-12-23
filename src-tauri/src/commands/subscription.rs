use crate::commands::downloads::remove_task;
use crate::core::AppResult;
use crate::core::host::Host;
use crate::downloader::runner::{EVENT_DOWNLOADS_CHANGED, EVENT_LIBRARY_CHANGED};
use crate::library::service::Library;
use crate::scheduler::{self, EVENT_SUBSCRIPTIONS_CHANGED};
use crate::subscription::groups::GroupSummary;
use crate::subscription::held::{self, HeldDownloads};
use crate::subscription::rules::VersionPin;
use crate::subscription::service::{
    DowngradeOffer, EpisodeRange, MISSING_GRACE, RefreshOutcome, ReleaseView, SubscriptionPatch, SubscriptionService, SubscriptionView, aired_count,
    missing_episodes,
};
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

pub async fn list_subscriptions(state: &Host) -> AppResult<Vec<SubscriptionView>> {
    let mut list = SubscriptionService::live(state).list().await?;
    let now = chrono::Utc::now();
    for view in &mut list {
        annotate(state, view, now);
    }
    Ok(list)
}

/// 补上放送信息、推算的已播集数和缺集；有精确放送时刻时优先使用
pub fn annotate(state: &Host, view: &mut SubscriptionView, now: chrono::DateTime<chrono::Utc>) {
    state.bangumi.data.annotate(std::slice::from_mut(&mut view.anime));
    view.aired_episodes = aired_count(&view.anime, now);
    // 缺集：播出已超过宽限期仍没选到版本的集，只看追番中、总集数已知的订阅
    // （长寿番不知道总集数时按开播日推算的集数偏差大，全部列为缺集只会是噪音）；
    // 刚追、还没检查过资源的番不算缺集：首次查找要几秒到几十秒，不能先报「没有符合要求的版本」
    // 在线追番模式不提示下载缺集（缺集靠点播时查询资源）
    let checked = view.subscription.last_checked_at.is_some() && state.gate.state() != crate::core::policy::GateState::Online;
    view.missing_episodes = match aired_count(&view.anime, now - MISSING_GRACE) {
        Some(aired) if checked && !view.subscription.download_hold && view.subscription.status == "active" && view.anime.eps.is_some_and(|e| e > 0) => {
            let have: BTreeSet<i64> = view.selected_episodes.iter().chain(&view.downloaded_episodes).copied().collect();
            missing_episodes(&view.subscription, aired, &have)
        }
        _ => Vec::new(),
    };
}

/// 一键追番：建立订阅后在后台立即刷新一次资源。
/// `range` 是追番弹窗里选的下载范围（长番必选），在首次刷新之前写入；已追番时忽略
pub async fn subscribe(state: &Host, anime_id: i64, range: Option<EpisodeRange>) -> AppResult<SubscriptionView> {
    // 资源库模式沿用原语义（界面已对长番要求选范围）；在线模式一键追番，不选范围的记为待确认
    let library = state.settings.read().await.general.watch_mode == crate::config::WatchMode::Library;
    let view = {
        let _guard = state.refresh_lock.lock().await;
        SubscriptionService::live(state)
            .subscribe_with(&state.bangumi, anime_id, range, library)
            .await?
    };
    let id = view.subscription.id;
    let host = state.clone();
    Host::spawn(async move {
        if let Err(e) = scheduler::refresh_one(&host, id).await {
            tracing::warn!(id, error = %e, "首次刷新失败");
        }
    });
    Ok(view)
}

/// 指定字幕组模式下点追番：先建草稿订阅并在后台搜一次资源，供用户挑选字幕组与版本；确认后才转为正式订阅。
/// 已正式追番时 `followed` 为真，界面直接关闭弹窗。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedSubscribe {
    pub draft_id: i64,
    pub followed: bool,
}

pub async fn prepare_subscribe(state: &Host, anime_id: i64) -> AppResult<PreparedSubscribe> {
    let svc = SubscriptionService::live(state);
    let (id, draft) = svc.subscribe_draft(&state.bangumi, anime_id).await?;
    if draft && svc.get(id).await?.last_checked_at.is_none() {
        let host = state.clone();
        Host::spawn(async move {
            if let Err(e) = scheduler::refresh_one(&host, id).await {
                tracing::warn!(id, error = %e, "追番前搜索资源失败");
            }
        });
    }
    Ok(PreparedSubscribe {
        draft_id: id,
        followed: !draft,
    })
}

/// 草稿的搜索进度与字幕组列表
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftStatus {
    /// 已完成一次搜索
    pub checked: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub groups: Vec<GroupSummary>,
}

pub async fn draft_status(state: &Host, draft_id: i64) -> AppResult<DraftStatus> {
    let svc = SubscriptionService::live(state);
    let sub = svc.get(draft_id).await?;
    Ok(DraftStatus {
        checked: sub.last_checked_at.is_some(),
        error: sub.last_error,
        notice: sub.last_notice,
        groups: svc.groups(draft_id).await?,
    })
}

fn parse_version(group: &Option<String>, version: Option<String>) -> AppResult<Option<VersionPin>> {
    SubscriptionService::check_group(group.as_deref())?;
    match version.filter(|_| group.as_deref().is_some_and(|g| !g.trim().is_empty())) {
        None => Ok(None),
        Some(v) => VersionPin::parse(&v)
            .map(Some)
            .ok_or_else(|| crate::core::AppError::validation("version", "版本无效")),
    }
}

/// 确认追番：草稿转正，按选定的字幕组与版本（都为空则按自动选种）选源并开始下载
pub async fn confirm_subscribe(
    state: &Host,
    draft_id: i64,
    group: Option<String>,
    version: Option<String>,
    range: Option<EpisodeRange>,
) -> AppResult<SubscriptionView> {
    let _effects = state.gate.effects.read().await;
    let version = parse_version(&group, version)?;
    let svc = SubscriptionService::live(state);
    let settings = state.settings.read().await.clone();
    let library = settings.general.watch_mode == crate::config::WatchMode::Library;
    let _guard = state.refresh_lock.lock().await;
    svc.confirm_draft(draft_id, group.as_deref(), version.as_ref(), range, library).await?;
    if svc.reevaluate(draft_id, &settings).await? > 0 {
        state.download_notify.notify_one();
    }
    drop(_guard);
    let anime_id = svc.get(draft_id).await?.anime_id;
    let mut view = svc.find_by_anime(anime_id).await?.ok_or(crate::core::AppError::NotFound)?;
    annotate(state, &mut view, chrono::Utc::now());
    state.emit(EVENT_SUBSCRIPTIONS_CHANGED);
    state.emit(EVENT_DOWNLOADS_CHANGED);
    Ok(view)
}

/// 追番后首次搜索完成时检查：已播出的集里按当前要求找不到版本、接受降级后能补上的（见 [`SubscriptionService::downgrade_offer`]）。
/// 还没搜索过、草稿、暂停、不知道已播集数，或这部番单独指定了清晰度或字幕（用户明确只要这一种）时为 None
pub async fn downgrade_offer(state: &Host, id: i64) -> AppResult<Option<DowngradeOffer>> {
    let svc = SubscriptionService::live(state);
    let sub = svc.get(id).await?;
    if sub.draft
        || sub.download_hold
        || sub.status != "active"
        || sub.last_checked_at.is_none()
        || state.settings.read().await.general.watch_mode == crate::config::WatchMode::Online
    {
        return Ok(None);
    }
    let Some(mut view) = svc.find_by_anime(sub.anime_id).await? else {
        return Ok(None);
    };
    state.bangumi.data.annotate(std::slice::from_mut(&mut view.anime));
    // 与缺集提示同一口径：播出超过宽限期（字幕组通常一两天内发布），且总集数已知（长寿番按开播日推算的集数不准）
    if view.anime.eps.is_none_or(|e| e <= 0) {
        return Ok(None);
    }
    let Some(aired) = aired_count(&view.anime, chrono::Utc::now() - MISSING_GRACE) else {
        return Ok(None);
    };
    let have: BTreeSet<i64> = view.selected_episodes.iter().chain(&view.downloaded_episodes).copied().collect();
    let needed = missing_episodes(&view.subscription, aired, &have);
    let settings = state.settings.read().await.clone();
    svc.downgrade_offer(&view.subscription, &settings, &needed).await
}

/// 接受降级：记入订阅后按新要求重新选集
pub async fn accept_downgrade(state: &Host, id: i64, tiers: Vec<String>) -> AppResult<SubscriptionView> {
    let _effects = state.gate.effects.read().await;
    crate::core::policy::require_library_mode(&*state.settings.read().await)?;
    let svc = SubscriptionService::live(state);
    let _guard = state.refresh_lock.lock().await;
    svc.accept_downgrade(id, &tiers).await?;
    let settings = state.settings.read().await.clone();
    if svc.reevaluate(id, &settings).await? > 0 {
        state.download_notify.notify_one();
    }
    drop(_guard);
    let anime_id = svc.get(id).await?.anime_id;
    let mut view = svc.find_by_anime(anime_id).await?.ok_or(crate::core::AppError::NotFound)?;
    annotate(state, &mut view, chrono::Utc::now());
    state.emit(EVENT_SUBSCRIPTIONS_CHANGED);
    state.emit(EVENT_DOWNLOADS_CHANGED);
    Ok(view)
}

/// 放弃追番（关闭选组弹窗）：删除草稿
pub async fn cancel_subscribe(state: &Host, draft_id: i64) -> AppResult<()> {
    let _guard = state.refresh_lock.lock().await;
    SubscriptionService::live(state).discard_draft(draft_id).await
}

/// 中途更换字幕组：已下载完成的集保留，未完成的集（排队、下载中、等待资源）移除后按新字幕组重新选。
/// 有任务在下载内核里而内核没运行时整体不动，稍后重试。
pub async fn switch_group(state: &Host, id: i64, group: Option<String>, version: Option<String>) -> AppResult<SubscriptionView> {
    let _effects = state.gate.effects.read().await;
    crate::core::policy::require_library_mode(&*state.settings.read().await)?;
    let version = parse_version(&group, version)?;
    let _downloads_guard = state.download_cleanup_lock.lock().await;
    let _guard = state.refresh_lock.lock().await;
    let svc = SubscriptionService::live(state);
    let tasks = svc.unfinished_tasks(id).await?;
    if tasks.iter().any(|(_, in_engine, _)| *in_engine) && !matches!(state.engine.status().await, crate::downloader::engine::EngineStatus::Running { .. }) {
        return Err(crate::core::AppError::Conflict("下载内核未运行，暂时无法更换字幕组，请稍后再试".into()));
    }
    let mut released = Vec::new();
    for (task, _, release) in tasks {
        remove_task(state, task, true).await?;
        released.extend(release);
    }
    let settings = state.settings.read().await.clone();
    if svc.switch_group(id, group.as_deref(), version.as_ref(), &released, &settings).await? > 0 {
        state.download_notify.notify_one();
    }
    let anime_id = svc.get(id).await?.anime_id;
    let mut view = svc.find_by_anime(anime_id).await?.ok_or(crate::core::AppError::NotFound)?;
    annotate(state, &mut view, chrono::Utc::now());
    state.emit(EVENT_SUBSCRIPTIONS_CHANGED);
    state.emit(EVENT_DOWNLOADS_CHANGED);
    Ok(view)
}

/// 取消追番：移除这部番的下载任务并删除已下载的文件，清理媒体库已登记的该番视频及外挂字幕，最后删除订阅。
/// 任一下载任务删不掉（例如下载内核未运行）时整体中止，订阅保留，可以稍后重试。
pub async fn unsubscribe(state: &Host, id: i64, expected_mode: Option<crate::config::WatchMode>, delete_library: Option<bool>) -> AppResult<()> {
    let _effects = state.gate.effects.read().await;
    // 先等正在进行的入库结束，避免等大文件复制时占用刷新锁
    let _downloads_guard = state.download_cleanup_lock.lock().await;
    // 持刷新锁：清理期间不会有刷新为这部番再选出新资源
    let _guard = state.refresh_lock.lock().await;
    if let Some(expected) = expected_mode
        && expected != state.settings.read().await.general.watch_mode
    {
        return Err(crate::core::AppError::conflict_t("watchModeChanged", "追番模式已切换，请重新确认取消追番"));
    }
    unsubscribe_locked(state, id, delete_library.unwrap_or(false)).await
}

pub(super) async fn unsubscribe_locked(state: &Host, id: i64, delete_library: bool) -> AppResult<()> {
    let svc = SubscriptionService::live(state);
    let anime_id = svc.get(id).await?.anime_id;
    let library_dir = state.settings.read().await.storage.library_dir.clone();
    if state.settings.read().await.general.watch_mode == crate::config::WatchMode::Online {
        return unsubscribe_only(state, &svc, id, anime_id, delete_library, &library_dir).await;
    }
    let tasks: Vec<(i64, bool)> =
        sqlx::query_as("SELECT id, attempts > 0 AND info_hash IS NOT NULL FROM download_task WHERE subscription_id = ? OR anime_id = ?")
            .bind(id)
            .bind(anime_id)
            .fetch_all(&state.db)
            .await?;
    // 先整体检查：已交给下载内核的任务要靠内核删除文件，内核没在运行时什么都不动，避免删到一半
    if tasks.iter().any(|(_, in_engine)| *in_engine) && !matches!(state.engine.status().await, crate::downloader::engine::EngineStatus::Running { .. }) {
        return Err(crate::core::AppError::Conflict(
            "下载内核未运行，暂时无法删除这部番已下载的文件，请稍后再取消追番".into(),
        ));
    }
    // 预检媒体库目录写权限：删不掉时直接中止，避免先删掉下载任务留下无法清理的库文件
    Library { db: &state.db }.check_delete_anime(anime_id, &library_dir).await?;
    for (task, _) in tasks {
        remove_task(state, task, true).await?;
    }
    let removed = match (Library { db: &state.db }).delete_anime(anime_id, &library_dir).await {
        Ok(n) => n,
        Err(e) => {
            state.emit(EVENT_DOWNLOADS_CHANGED);
            state.emit(EVENT_LIBRARY_CHANGED);
            return Err(e);
        }
    };
    svc.unsubscribe(id).await?;
    tracing::info!(id, anime_id, removed, "已取消追番并清理文件");
    state.emit(EVENT_SUBSCRIPTIONS_CHANGED);
    state.emit(EVENT_DOWNLOADS_CHANGED);
    state.emit(EVENT_LIBRARY_CHANGED);
    Ok(())
}

/// 修改订阅设置；改了选源偏好时，尚未开始下载的集按新偏好重新选择。
/// 在线追番模式的取消追番：默认只解除订阅。正式库文件、观看记录与正在进行的在线播放保留；
/// 若用户勾选了同时删除媒体库文件（`delete_library`），则预检并清理已登记的库内文件。
/// 未派发的自动任务撤销，已派发未完成的任务停止传输并解除自动调度归属（下载页仍可手动管理），切回资源库模式也不会补下
pub(crate) async fn unsubscribe_only(
    state: &Host,
    svc: &SubscriptionService<'_>,
    id: i64,
    anime_id: i64,
    delete_library: bool,
    library_dir: &std::path::Path,
) -> AppResult<()> {
    if delete_library {
        Library { db: &state.db }.check_delete_anime(anime_id, library_dir).await?;
    }
    let tasks: Vec<(i64, Option<String>, bool, bool)> =
        sqlx::query_as("SELECT id, info_hash, attempts > 0 AND (state <> 'queued' OR dispatched_at IS NOT NULL), completed_at IS NOT NULL FROM download_task WHERE subscription_id = ?")
            .bind(id)
            .fetch_all(&state.db)
            .await?;
    for (task, hash, dispatched, completed) in tasks {
        if completed {
            continue;
        }
        if !dispatched {
            sqlx::query("DELETE FROM download_task WHERE id = ? AND (attempts = 0 OR (state='queued' AND dispatched_at IS NULL))")
                .bind(task)
                .execute(&state.db)
                .await?;
            continue;
        }
        if let Some(hash) = hash
            && let Err(e) = state.engine.pause(&hash).await
        {
            tracing::debug!(task, error = %e, "停止已解除归属任务的传输失败");
        }
        sqlx::query("UPDATE download_task SET detached = 1, policy_paused = 0 WHERE id = ?")
            .bind(task)
            .execute(&state.db)
            .await?;
    }
    let mut removed = 0;
    if delete_library {
        removed = match (Library { db: &state.db }).delete_anime(anime_id, library_dir).await {
            Ok(n) => n,
            Err(e) => {
                state.emit(EVENT_DOWNLOADS_CHANGED);
                state.emit(EVENT_LIBRARY_CHANGED);
                return Err(e);
            }
        };
    }
    // 任务的订阅与资源引用随订阅删除置空（外键 ON DELETE SET NULL），detached 防止按番剧回退查询时再被调度
    svc.unsubscribe(id).await?;
    tracing::info!(id, anime_id, removed, delete_library, "在线追番模式：已取消追番");
    state.emit(EVENT_SUBSCRIPTIONS_CHANGED);
    state.emit(EVENT_DOWNLOADS_CHANGED);
    if delete_library {
        state.emit(EVENT_LIBRARY_CHANGED);
    }
    Ok(())
}

pub async fn update_subscription(state: &Host, id: i64, patch: SubscriptionPatch) -> AppResult<SubscriptionView> {
    let _effects = state.gate.effects.read().await;
    let reselect = patch.affects_selection();
    let range_chosen = patch.confirm_range == Some(true);
    let svc = SubscriptionService::live(state);
    // 改集数偏移会在媒体库里挪文件：与下载整理、取消追番互斥。加锁顺序与取消追番一致（先清理锁再刷新锁）
    let _downloads_guard = match patch.episode_offset {
        Some(_) => Some(state.download_cleanup_lock.lock().await),
        None => None,
    };
    let _guard = state.refresh_lock.lock().await;
    let (mut view, delta) = svc.update_with_delta(id, patch).await?;
    // 在这台设备上选定下载范围就是确认下载；在线模式只是改设置，切到资源库模式时仍要确认
    if range_chosen && view.subscription.download_hold && state.settings.read().await.general.watch_mode == crate::config::WatchMode::Library {
        held::release(&state.db, &[id], held::Scope::Keep).await?;
        view.subscription.download_hold = false;
    }
    if delta != 0 {
        let library_dir = state.settings.read().await.storage.library_dir.clone();
        if svc.relabel_library(id, delta, &library_dir).await? {
            state.emit(EVENT_LIBRARY_CHANGED);
        }
    }
    if reselect && state.gate.open() {
        let settings = state.settings.read().await.clone();
        if svc.reevaluate(id, &settings).await? > 0 {
            state.download_notify.notify_one();
        }
        view = svc.find_by_anime(view.subscription.anime_id).await?.unwrap_or(view);
        state.emit(EVENT_DOWNLOADS_CHANGED);
    }
    Ok(view)
}

/// 从账号同步来、还没确认下载的追番，以及各需多少空间
pub async fn get_held_downloads(state: &Host) -> AppResult<HeldDownloads> {
    held::plan(state).await
}

/// 确认下载：放开所选追番的自动下载，立即选集；还没查过资源的随后刷新。
/// `unwatched_only`：现在已看过的集在这台设备上略过
pub async fn start_held_downloads(state: &Host, ids: Vec<i64>, unwatched_only: bool) -> AppResult<()> {
    let _effects = state.gate.effects.read().await;
    let settings = state.settings.read().await.clone();
    crate::core::policy::require_library_mode(&settings)?;
    if !state.gate.open() {
        return Err(crate::core::AppError::conflict_t("storageNotReady", "请先设置可用的保存位置"));
    }
    let _guard = state.refresh_lock.lock().await;
    let mut refresh = false;
    let scope = if unwatched_only { held::Scope::Unwatched } else { held::Scope::All };
    for id in held::release(&state.db, &ids, scope).await? {
        let svc = SubscriptionService::live(state);
        refresh |= svc.get(id).await?.last_checked_at.is_none();
        if svc.reevaluate(id, &settings).await? > 0 {
            state.download_notify.notify_one();
        }
    }
    drop(_guard);
    if refresh {
        state.trigger_refresh();
    }
    state.emit(EVENT_SUBSCRIPTIONS_CHANGED);
    state.emit(EVENT_DOWNLOADS_CHANGED);
    Ok(())
}

/// 手动「改用此版本」：同集其他版本未完成的下载会被移除；已完成的文件在新版本整理时替换（旧文件进回收站）。
pub async fn choose_release(state: &Host, release_id: i64, episode: Option<i64>) -> AppResult<()> {
    let _effects = state.gate.effects.read().await;
    crate::core::policy::require_library_mode(&*state.settings.read().await)?;
    let tasks = SubscriptionService::live(state).choose_release(release_id, episode).await?;
    // 选源已生效；旧任务移除失败（如内核暂不可用）由下载循环持续重试，不把整个操作报成失败
    let _downloads_guard = state.download_cleanup_lock.lock().await;
    for id in tasks {
        if let Err(e) = remove_task(state, id, true).await {
            tracing::warn!(id, error = %e, "移除被替换版本的任务失败，稍后重试");
        }
    }
    state.download_notify.notify_one();
    state.emit(EVENT_SUBSCRIPTIONS_CHANGED);
    state.emit(EVENT_DOWNLOADS_CHANGED);
    Ok(())
}

pub async fn list_release_groups(state: &Host, subscription_id: i64) -> AppResult<Vec<GroupSummary>> {
    SubscriptionService::live(state).groups(subscription_id).await
}

pub async fn list_releases(state: &Host, subscription_id: i64) -> AppResult<Vec<ReleaseView>> {
    SubscriptionService::live(state).releases(subscription_id).await
}

pub async fn refresh_subscription(state: &Host, id: i64) -> AppResult<RefreshOutcome> {
    scheduler::refresh_one(state, id).await
}

pub async fn refresh_all_subscriptions(state: &Host) -> AppResult<()> {
    state.trigger_refresh();
    Ok(())
}

/// 订阅导出文件的格式标识与版本
const EXPORT_FORMAT: &str = "aninest-subscriptions";
const EXPORT_VERSION: u32 = 1;
const MAX_IMPORT: usize = 2000;

/// 导出文件里的一条订阅：只含用户设置，不含资源、下载记录等可重新获取的数据
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedSubscription {
    pub anime_id: i64,
    /// 方便阅读，导入时不用
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub keyword: Option<String>,
    #[serde(default)]
    pub custom_feed_url: Option<String>,
    #[serde(default)]
    pub group_name: Option<String>,
    #[serde(default)]
    pub resolution: Option<String>,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub include_words: String,
    #[serde(default)]
    pub exclude_words: String,
    #[serde(default)]
    pub include_any: bool,
    #[serde(default)]
    pub episode_offset: Option<i64>,
    #[serde(default)]
    pub start_episode: Option<i64>,
    #[serde(default)]
    pub skipped_episodes: String,
    /// 指定的版本（与 group_name 一起生效）
    #[serde(default)]
    pub pinned_version: Option<String>,
    /// 接受的降级档位（逗号分隔）
    #[serde(default)]
    pub accepted_downgrade: String,
    /// 下载范围是否已确认；旧备份没有这个字段（视为已确认）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_confirmed: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionExport {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub exported_at: String,
    pub subscriptions: Vec<ExportedSubscription>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub added: usize,
    /// 已经在追的番，保持现有设置不变
    pub skipped: usize,
    /// 导入失败的番与原因
    pub failed: Vec<String>,
}

/// 导出全部订阅的设置（桌面版与 NAS 版之间迁移用）
pub async fn export_subscriptions(state: &Host) -> AppResult<SubscriptionExport> {
    let list = SubscriptionService::live(state).list().await?;
    let subscriptions = list
        .into_iter()
        .map(|v| {
            let s = v.subscription;
            ExportedSubscription {
                anime_id: s.anime_id,
                name: v.anime.display_name().to_owned(),
                status: Some(s.status),
                archived: s.archived_at.is_some(),
                keyword: Some(s.keyword),
                custom_feed_url: s.custom_feed_url,
                group_name: s.group_name,
                resolution: s.resolution,
                subtitle: s.subtitle,
                include_words: s.include_words,
                exclude_words: s.exclude_words,
                include_any: s.include_any,
                episode_offset: s.episode_offset,
                start_episode: s.start_episode,
                skipped_episodes: s.skipped_episodes,
                pinned_version: s.pinned_version,
                accepted_downgrade: s.accepted_downgrade,
                range_confirmed: Some(s.range_confirmed),
            }
        })
        .collect();
    Ok(SubscriptionExport {
        format: EXPORT_FORMAT.into(),
        version: EXPORT_VERSION,
        exported_at: chrono::Utc::now().to_rfc3339(),
        subscriptions,
    })
}

/// 导入订阅：已在追的番跳过，其余按 Bangumi 条目建立订阅并套用导出时的设置，完成后在后台检查一轮。
pub async fn import_subscriptions(state: &Host, data: serde_json::Value) -> AppResult<ImportReport> {
    let data: SubscriptionExport = serde_json::from_value(data).map_err(|_| crate::core::AppError::validation("file", "不是 AniNest 导出的订阅文件"))?;
    if data.format != EXPORT_FORMAT {
        return Err(crate::core::AppError::validation("file", "不是 AniNest 导出的订阅文件"));
    }
    if data.version > EXPORT_VERSION {
        return Err(crate::core::AppError::validation("file", "订阅文件来自更新的版本，请先升级 AniNest"));
    }
    if data.subscriptions.len() > MAX_IMPORT {
        return Err(crate::core::AppError::validation("file", format!("一次最多导入 {MAX_IMPORT} 部")));
    }
    let svc = SubscriptionService::live(state);
    let mut report = ImportReport::default();
    for item in data.subscriptions {
        let label = if item.name.is_empty() { item.anime_id.to_string() } else { item.name.clone() };
        if svc.find_by_anime(item.anime_id).await?.is_some() {
            report.skipped += 1;
            continue;
        }
        let _guard = state.refresh_lock.lock().await;
        let id = match svc.subscribe_draft(&state.bangumi, item.anime_id).await {
            Ok((id, true)) => id,
            Ok((_, false)) => {
                report.skipped += 1;
                continue;
            }
            Err(e) => {
                report.failed.push(format!("{label}：{e}"));
                continue;
            }
        };
        let paused = item.archived || item.status.as_deref() == Some("paused");
        let patch = SubscriptionPatch {
            status: Some(if paused { "paused" } else { "active" }.into()),
            keyword: item.keyword.filter(|k| !k.trim().is_empty()),
            custom_feed_url: item.custom_feed_url,
            group_name: item.group_name.clone(),
            resolution: item.resolution,
            subtitle: item.subtitle,
            include_words: Some(item.include_words),
            exclude_words: Some(item.exclude_words),
            episode_offset: item.episode_offset,
            start_episode: item.start_episode,
            skipped_episodes: Some(item.skipped_episodes),
            include_any: Some(item.include_any),
            archived: Some(item.archived),
            accepted_downgrade: Some(item.accepted_downgrade),
            // 旧备份没有这个字段：沿用原范围语义，视为已确认
            confirm_range: Some(item.range_confirmed.unwrap_or(true)),
        };
        let pin = item.pinned_version.as_deref().and_then(VersionPin::parse);
        let group = item.group_name.clone();
        let result = async {
            svc.update_with_delta(id, patch).await?;
            if pin.is_some() {
                svc.pin_version(id, group.as_deref(), pin.as_ref()).await?;
            }
            sqlx::query("UPDATE subscription SET draft = 0, created_at = CURRENT_TIMESTAMP WHERE id = ?")
                .bind(id)
                .execute(&state.db)
                .await?;
            AppResult::Ok(())
        }
        .await;
        match result {
            Ok(()) => report.added += 1,
            Err(e) => {
                svc.discard_draft(id).await?;
                report.failed.push(format!("{label}：{e}"));
            }
        }
    }
    if report.added > 0 {
        state.emit(EVENT_SUBSCRIPTIONS_CHANGED);
        state.trigger_refresh();
    }
    Ok(report)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::sync::{Mutex, Notify, RwLock};

    use super::*;
    use crate::core::host::Platform;
    use crate::core::state::AppState;

    struct Silent;
    impl Platform for Silent {
        fn emit(&self, _: &'static str) {}
    }

    pub(crate) async fn host(dir: &std::path::Path) -> Host {
        let paths = crate::core::paths::AppPaths::from_root(dir);
        let db = crate::database::connect(&dir.join("test.db")).await.expect("db");
        let mut settings = crate::config::Settings::default();
        settings.storage.library_dir = dir.join("lib");
        settings.storage.download_dir = dir.join("dl");
        settings.storage.dirs_confirmed = true;
        std::fs::create_dir_all(&settings.storage.library_dir).expect("lib");
        std::fs::create_dir_all(&settings.storage.download_dir).expect("dl");
        let gate = crate::core::policy::Gate::new(&settings);
        let http = Arc::new(crate::providers::http::Http::new(&settings.network, db.clone()).expect("http"));
        let state = AppState {
            paths,
            bangumi: crate::providers::bangumi::Bangumi::new(http.clone()),
            custom_rss: crate::providers::source::CustomRss::new(http.clone()),
            sites: crate::providers::sites::SiteSearch::new(http.clone()),
            http,
            db,
            minimize_to_tray: Default::default(),
            onboarding: Default::default(),
            ui_active_at: Default::default(),
            settings: RwLock::new(settings),
            log: crate::core::logging::LogHandle::for_test(),
            refresh_lock: Mutex::new(()),
            download_cleanup_lock: Mutex::new(()),
            engine: Arc::new(crate::downloader::engine::UnavailableEngine {
                reason: "测试".into(),
                failed: false,
            }),
            library_probes: Default::default(),
            download_notify: Notify::new(),
            player: Default::default(),
            online: Arc::new(crate::online::stream::Manager::new(dir.join("online-stream"))),
            gate,
        };
        Host::new(state, Box::new(Silent), None)
    }

    #[tokio::test]
    async fn new_subscription_reports_no_missing_episodes_before_first_check() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let host = host(tmp.path()).await;
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn, air_date, eps) VALUES (1, 'n', '番', '2020-01-01', 12);
             INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, '番');",
        )
        .execute(&host.db)
        .await
        .expect("seed");
        let missing = |list: Vec<SubscriptionView>| list[0].missing_episodes.clone();
        assert!(missing(list_subscriptions(&host).await.expect("list")).is_empty(), "还没查找过资源，不报缺集");

        sqlx::query("UPDATE subscription SET last_checked_at = CURRENT_TIMESTAMP")
            .execute(&host.db)
            .await
            .expect("check");
        assert_eq!(missing(list_subscriptions(&host).await.expect("list")), (1..=12).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn unsubscribe_waits_for_download_cleanup_without_holding_refresh_lock() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let host = host(tmp.path()).await;
        sqlx::raw_sql("INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番'); INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, '番');")
            .execute(&host.db)
            .await
            .expect("seed");

        // 模拟下载循环正在整理：持有清理锁期间，取消追番必须等待，且不能先占住刷新锁
        let cleanup = host.download_cleanup_lock.lock().await;
        let task = tokio::spawn({
            let host = host.clone();
            async move { unsubscribe(&host, 1, None, None).await }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!task.is_finished(), "整理未结束时取消追番不应完成");
        assert!(host.refresh_lock.try_lock().is_ok(), "等待整理期间不应占用刷新锁");
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscription")
            .fetch_one(&host.db)
            .await
            .expect("count");
        assert_eq!(left, 1);

        drop(cleanup);
        task.await.expect("join").expect("unsubscribe");
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscription")
            .fetch_one(&host.db)
            .await
            .expect("count");
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn unsubscribe_removes_library_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let host = host(tmp.path()).await;
        let file = tmp.path().join("lib").join("番").join("01.mkv");
        std::fs::create_dir_all(file.parent().expect("dir")).expect("mkdir");
        std::fs::write(&file, b"x").expect("write");
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番'); INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, '番');")
            .execute(&host.db)
            .await
            .expect("seed");
        sqlx::query("INSERT INTO media_file (anime_id, title, episode, path, size, source) VALUES (1, '番', 1, ?, 1, 'download')")
            .bind(file.to_string_lossy().to_string())
            .execute(&host.db)
            .await
            .expect("media");

        host.settings.write().await.storage.library_dir = tmp.path().join("lib");
        unsubscribe(&host, 1, None, None).await.expect("unsubscribe");
        let subs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscription")
            .fetch_one(&host.db)
            .await
            .expect("count");
        let files: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_file").fetch_one(&host.db).await.expect("count");
        assert_eq!((subs, files), (0, 0));
        assert!(!file.exists(), "取消追番时清理媒体库文件");
    }

    #[tokio::test]
    async fn unsubscribe_online_can_optionally_delete_library_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let host = host(tmp.path()).await;
        let file = tmp.path().join("lib").join("番").join("01.mkv");
        std::fs::create_dir_all(file.parent().expect("dir")).expect("mkdir");
        std::fs::write(&file, b"x").expect("write");
        sqlx::raw_sql("INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番'); INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, '番');")
            .execute(&host.db)
            .await
            .expect("seed");
        sqlx::query("INSERT INTO media_file (anime_id, title, episode, path, size, source) VALUES (1, '番', 1, ?, 1, 'download')")
            .bind(file.to_string_lossy().to_string())
            .execute(&host.db)
            .await
            .expect("media");

        {
            let mut s = host.settings.write().await;
            s.general.watch_mode = crate::config::WatchMode::Online;
            s.storage.library_dir = tmp.path().join("lib");
        }
        unsubscribe(&host, 1, Some(crate::config::WatchMode::Online), Some(true))
            .await
            .expect("unsubscribe online with library delete");
        let subs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscription")
            .fetch_one(&host.db)
            .await
            .expect("count");
        let files: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_file").fetch_one(&host.db).await.expect("count");
        assert_eq!((subs, files), (0, 0));
        assert!(!file.exists(), "在线模式勾选删除库文件时应清理媒体库文件");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unsubscribe_prechecks_unwritable_library_before_removing_downloads() {
        use std::os::unix::fs::PermissionsExt;
        // root 用户绕过目录权限检查，跳过此权限测试
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let tmp = tempfile::tempdir().expect("tempdir");
        let host = host(tmp.path()).await;
        let dir = tmp.path().join("lib").join("番");
        let file = dir.join("01.mkv");
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(&file, b"x").expect("write");
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番');
             INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, '番');
             INSERT INTO download_task (id, subscription_id, anime_id, title, torrent_url, tag, save_path, state, attempts) VALUES (10, 1, 1, 'ep1', 'magnet:?xt=urn:btih:0000000000000000000000000000000000000001', 't10', '/tmp', 'queued', 0);",
        )
        .execute(&host.db)
        .await
        .expect("seed");
        sqlx::query("INSERT INTO media_file (anime_id, title, episode, path, size, source) VALUES (1, '番', 1, ?, 1, 'download')")
            .bind(file.to_string_lossy().to_string())
            .execute(&host.db)
            .await
            .expect("media");
        host.settings.write().await.storage.library_dir = tmp.path().join("lib");

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("chmod 555");
        let err = unsubscribe(&host, 1, None, None).await.expect_err("should fail precheck");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("restore perms");

        assert!(err.to_string().contains("PUID/PGID"), "报错应提示 PUID/PGID: {err}");
        let tasks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM download_task")
            .fetch_one(&host.db)
            .await
            .expect("tasks");
        let subs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscription").fetch_one(&host.db).await.expect("subs");
        assert_eq!((tasks, subs), (1, 1), "预检失败时不得删除下载任务或订阅");
    }

    #[tokio::test]
    async fn export_then_import_skips_existing_and_rejects_foreign_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let host = host(tmp.path()).await;
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番');
             INSERT INTO subscription (id, anime_id, keyword, include_words, start_episode, skipped_episodes, include_any, status, archived_at)
             VALUES (1, 1, '番 关键字', 'a b', 3, '5,7-8', 1, 'paused', '2026-12-01 00:00:00');",
        )
        .execute(&host.db)
        .await
        .expect("seed");
        let exported = export_subscriptions(&host).await.expect("export");
        let json = serde_json::to_value(&exported).expect("json");
        assert_eq!(json["format"], EXPORT_FORMAT);
        let item = &json["subscriptions"][0];
        assert_eq!(
            (
                item["animeId"].as_i64(),
                item["keyword"].as_str(),
                item["startEpisode"].as_i64(),
                item["skippedEpisodes"].as_str()
            ),
            (Some(1), Some("番 关键字"), Some(3), Some("5,7-8"))
        );
        assert_eq!((item["includeAny"].as_bool(), item["archived"].as_bool()), (Some(true), Some(true)));

        let report = import_subscriptions(&host, json).await.expect("import");
        assert_eq!((report.added, report.skipped, report.failed.len()), (0, 1, 0), "已在追的番跳过");
        assert!(
            import_subscriptions(&host, serde_json::json!({ "format": "other", "version": 1, "subscriptions": [] }))
                .await
                .is_err()
        );
        assert!(import_subscriptions(&host, serde_json::json!([1, 2])).await.is_err());
        assert!(
            import_subscriptions(&host, serde_json::json!({ "format": EXPORT_FORMAT, "version": 99, "subscriptions": [] }))
                .await
                .is_err()
        );
    }
}
