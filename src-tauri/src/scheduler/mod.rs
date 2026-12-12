//! 订阅刷新调度器：定时检查到期的订阅（节奏见 [`cadence`]），也可被手动触发（检查全部）。
//! 同一时刻只有一个刷新任务在运行；应用退出时取消。

pub mod cadence;

use std::time::Duration;

use crate::core::host::Host;
use crate::core::state::AppState;
use crate::subscription::service::SubscriptionService;

pub const EVENT_SUBSCRIPTIONS_CHANGED: &str = "subscriptions-changed";
const TIMEOUT_MESSAGE: &str = "刷新超时，请检查网络或代理设置";
/// 单个订阅刷新的总时限：要容得下一次请求的三次重试（单次 30 秒）再加定位番剧页的几次请求
const PER_SUBSCRIPTION_TIMEOUT: Duration = Duration::from_secs(180);

/// 检查到期订阅的轮询间隔：比最短的检查间隔（10 分钟）短，到期的订阅最多晚这么久
const TICK: Duration = Duration::from_secs(5 * 60);

/// 启动调度循环：定时检查到期的订阅，也可由 [`Host::trigger_refresh`] 立即触发；应用退出时停止
pub fn spawn(host: Host) {
    Host::spawn(async move {
        let (n, c) = (host.refresh_signal(), host.cancel_token());
        // 启动后稍等片刻再刷新，避免与界面首屏加载争抢资源
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(8)) => {}
            _ = n.notified() => {}
            _ = c.cancelled() => return,
        }
        // 启动后的第一轮与手动刷新检查全部订阅（补上关闭期间错过的更新），其余只检查到期的
        let mut all = true;
        loop {
            run_once(&host, all).await;
            all = tokio::select! {
                _ = tokio::time::sleep(TICK) => false,
                _ = n.notified() => true,
                _ = c.cancelled() => break,
            };
        }
        tracing::info!("订阅调度器已停止");
    });
}

/// 预加载放送日历与当季番剧：启动后立即检查一次，之后每小时检查，超过更新周期才请求 Bangumi
/// （放送日历 6 小时、当季列表 12 小时、WEB 短片列表 1 天、往季 1 周）。页面打开时总能直接显示缓存。
/// 界面超过 [`IDLE_PAUSE`] 没人用就不再预加载，减少对官方接口的访问；下次打开页面时先显示旧缓存，再按需更新
pub fn spawn_list_warmer(host: Host) {
    Host::spawn(async move {
        let c = host.cancel_token();
        loop {
            let (year, season) = crate::providers::bangumi::current_season();
            // 补充数据（放送时刻、完结、别名）：当季半天、往季一周才更新
            match SubscriptionService::live(&host).air_months().await {
                Ok(extra) => host.bangumi.data.refresh(&extra).await,
                Err(e) => tracing::warn!(error = %e, "读取已追番剧失败"),
            }
            if ui_idle(&host) {
                tracing::debug!("界面长时间未使用，跳过预加载番剧列表");
                tokio::select! {
                    _ = tokio::time::sleep(WARM_CHECK_INTERVAL) => continue,
                    _ = c.cancelled() => break,
                }
            }
            if let Err(e) = host.bangumi.calendar(crate::providers::bangumi::Fetch::Refresh).await {
                tracing::warn!(error = %e, "预加载放送日历失败");
            }
            if let Err(e) = host.bangumi.season(year, season, crate::providers::bangumi::Fetch::Refresh).await {
                tracing::warn!(year, season, error = %e, "预加载当季番剧失败");
            }
            // 当季 WEB 短片列表：给放送表里的 WEB 条目补上类型（一天更新一次）
            if let Err(e) = host.bangumi.warm_category(year, season, crate::providers::bangumi::CAT_WEB).await {
                tracing::warn!(year, season, error = %e, "预加载当季 WEB 番剧失败");
            }
            // 放送表靠前几季的列表补回跨季仍在播的番；往季列表一周才更新一次
            for (year, season) in crate::providers::bangumi::previous_seasons(crate::providers::bangumi::CARRYOVER_SEASONS) {
                if let Err(e) = host.bangumi.season(year, season, crate::providers::bangumi::Fetch::Refresh).await {
                    tracing::warn!(year, season, error = %e, "预加载往季番剧失败");
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(WARM_CHECK_INTERVAL) => {}
                _ = c.cancelled() => break,
            }
        }
    });
}

/// 预加载的检查间隔：比更新周期短，保证缓存最多比更新周期旧一个间隔
const WARM_CHECK_INTERVAL: Duration = Duration::from_secs(3600);
/// 界面这么久没人用就暂停预加载番剧列表（追番刷新不受影响）
const IDLE_PAUSE: Duration = Duration::from_secs(24 * 3600);

pub(crate) fn ui_idle(host: &Host) -> bool {
    let last = host.ui_active_at.load(std::sync::atomic::Ordering::Relaxed);
    chrono::Utc::now().timestamp() - last > IDLE_PAUSE.as_secs() as i64
}

/// 刷新一个订阅；供调度器与「立即刷新」共用，持有全局刷新锁。
pub async fn refresh_one(app: &Host, id: i64) -> crate::core::AppResult<crate::subscription::service::RefreshOutcome> {
    let state = app;
    let _guard = state.refresh_lock.lock().await;
    let epoch = state.gate.epoch();
    let settings = state.settings.read().await.clone();
    let svc = SubscriptionService::live(state);
    let outcome = match tokio::time::timeout(
        PER_SUBSCRIPTION_TIMEOUT,
        svc.refresh(&state.custom_rss, &state.sites, &state.bangumi, &settings, id, (&state.gate, epoch)),
    )
    .await
    {
        Ok(Ok(o)) => o,
        // 出错时也已记下检查时间与错误：通知界面，否则刚追的番会一直显示「正在查找资源」
        Ok(Err(e)) => {
            app.emit(EVENT_SUBSCRIPTIONS_CHANGED);
            return Err(e);
        }
        Err(_) => {
            svc.mark_timeout(id).await;
            app.emit(EVENT_SUBSCRIPTIONS_CHANGED);
            return Err(crate::core::AppError::Network(TIMEOUT_MESSAGE.into()));
        }
    };
    drop(_guard);
    drop_replaced(state, &outcome.replaced_tasks).await;
    if outcome.selected > 0 {
        state.download_notify.notify_one();
    }
    app.emit(EVENT_SUBSCRIPTIONS_CHANGED);
    Ok(outcome)
}

async fn run_once(app: &Host, all: bool) {
    #[cfg(target_os = "android")]
    if !crate::android::foreground() {
        return;
    }
    let state = app;
    // 放置过久的追番草稿（选组弹窗被直接关掉、应用中途退出）
    match SubscriptionService::live(state).cleanup_drafts().await {
        Ok(n) if n > 0 => tracing::info!(count = n, "已清理过期的追番草稿"),
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "清理追番草稿失败"),
    }
    let infos = match SubscriptionService::live(state).poll_infos().await {
        Ok(infos) => infos,
        Err(e) => {
            tracing::error!(error = %e, "读取订阅失败");
            return;
        }
    };
    let base = Duration::from_secs(u64::from(state.settings.read().await.subscription.refresh_interval_minutes) * 60);
    let now = chrono::Utc::now();
    let ids: Vec<i64> = infos.into_iter().filter(|i| all || i.due(base, now)).map(|i| i.id).collect();
    if ids.is_empty() {
        return;
    }
    tracing::info!(count = ids.len(), "开始刷新订阅");
    let mut any_selected = false;
    let mut replaced = Vec::new();
    {
        let svc = SubscriptionService::live(state);
        for id in ids {
            #[cfg(target_os = "android")]
            if !crate::android::foreground() {
                break;
            }
            // 逐个订阅持锁：手动刷新可以插在两个订阅之间，不必等整批跑完
            let _guard = state.refresh_lock.lock().await;
            let epoch = state.gate.epoch();
            let settings = state.settings.read().await.clone();
            match tokio::time::timeout(
                PER_SUBSCRIPTION_TIMEOUT,
                svc.refresh(&state.custom_rss, &state.sites, &state.bangumi, &settings, id, (&state.gate, epoch)),
            )
            .await
            {
                Ok(Ok(o)) => {
                    any_selected |= o.selected > 0;
                    replaced.extend(o.replaced_tasks.iter().copied());
                    tracing::info!(id, new = o.new_releases, selected = o.selected, "订阅已刷新");
                }
                Ok(Err(e)) => tracing::warn!(id, error = %e, "订阅刷新失败"),
                Err(_) => {
                    tracing::warn!(id, "订阅刷新超时");
                    svc.mark_timeout(id).await;
                }
            }
            drop(_guard);
            // 对外部站点保持礼貌的请求间隔
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
    }
    drop_replaced(state, &replaced).await;
    if any_selected {
        state.download_notify.notify_one();
    }
    app.emit(EVENT_SUBSCRIPTIONS_CHANGED);
    if state.gate.open() {
        check_missing(app).await;
    }
}

/// 缺集提醒：刷新后检查，最多每 6 小时一次
async fn check_missing(app: &Host) {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.is_some_and(|t| t.elapsed() < MISSING_CHECK_INTERVAL) {
            return;
        }
        *last = Some(std::time::Instant::now());
    }
    if let Err(e) = crate::notify::missing::check(app).await {
        tracing::warn!(error = %e, "检查缺集失败");
    }
}

const MISSING_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 3600);

/// 洗版后移除旧版本的下载任务与下载目录中的数据（媒体库里的旧文件等新版本入库时再替换）
pub(crate) async fn drop_replaced(state: &AppState, tasks: &[i64]) {
    let _effects = state.gate.effects.read().await;
    if tasks.is_empty() || !state.gate.open() {
        return;
    }
    // 与下载整理互斥：调用方已释放刷新锁，单独取清理锁不会与取消追番形成相反的加锁顺序
    let _guard = state.download_cleanup_lock.lock().await;
    for id in tasks {
        if let Err(e) = crate::commands::downloads::remove_task(state, *id, true).await {
            tracing::warn!(id, error = %e, "移除被替换的下载任务失败");
        }
    }
    state.download_notify.notify_one();
}
