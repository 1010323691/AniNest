//! 下载后台循环：提交新任务、同步进度、完成后整理媒体库。

use std::time::Duration;

use super::engine::{DownloadEngine, EngineStatus, TorrentInfo, TorrentState};
use super::service::Downloads;
use crate::config::Settings;
use crate::core::host::Host;
use crate::core::state::AppState;
use crate::subscription::service::{SubscriptionService, Switch};

pub const EVENT_DOWNLOADS_CHANGED: &str = "downloads-changed";
pub const EVENT_LIBRARY_CHANGED: &str = "library-changed";
const TICK: Duration = Duration::from_secs(2);

pub fn spawn(app: Host) {
    Host::spawn(async move {
        let cancel = app.cancel_token().clone();
        {
            let state = &app;
            let settings = state.settings.read().await.clone();
            if let Err(e) = state.engine.apply_settings(&settings).await {
                tracing::warn!(error = %e, "应用下载设置失败");
            }
            if let Err(e) = (crate::library::service::Library { db: &state.db }).recover_replacements().await {
                tracing::warn!(error = %e, "检查中断的文件替换失败");
            }
            // 旧版本入库的文件统一改成标准命名（可重复执行，已规整的不动）
            migrate_layout(&app).await;
            // 续作归入第一季的系列目录：系列要联网解析，放到后台，不耽误下载；解析出新归属后再挪一次文件
            let bg = app.clone();
            Host::spawn(async move {
                match crate::library::series::resolve_pending(&bg.db, &bg.bangumi).await {
                    Ok(0) => {}
                    Ok(n) => {
                        tracing::info!(n, "已解析番剧所属系列");
                        migrate_layout(&bg).await;
                    }
                    Err(e) => tracing::warn!(error = %e, "解析番剧所属系列失败"),
                }
            });
            sweep_empty_task_dirs(&settings.storage.download_dir);
            if let Err(e) = (Downloads { db: &state.db }).reset_active_time().await {
                tracing::warn!(error = %e, "重置无进度计时失败");
            }
        }
        let mut last = std::time::Instant::now();
        loop {
            let state = &app;
            let settings = state.settings.read().await.clone();
            let downloads = Downloads { db: &state.db };
            {
                // 取消追番清理任务期间，不为即将删除的订阅创建新任务
                let _guard = state.download_cleanup_lock.lock().await;
                if let Err(e) = downloads.enqueue_selected(&settings.storage.download_dir).await {
                    tracing::warn!(error = %e, "创建下载任务失败");
                }
            }
            // 两次循环之间的实际间隔（上限一分钟，系统休眠等不计入无进度时间）
            let elapsed = last.elapsed().as_secs().min(60) as i64;
            last = std::time::Instant::now();
            if matches!(state.engine.status().await, EngineStatus::Running { .. }) {
                if let Err(e) = tick(&app, state, state.engine.as_ref(), &settings, elapsed).await {
                    tracing::debug!(error = %e, "下载同步失败");
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = state.download_notify.notified() => {}
                _ = cancel.cancelled() => break,
            }
        }
        tracing::info!("下载循环已停止");
    });
}

/// 按统一命名与系列目录整理媒体库里的文件；挪文件期间与取消追番互斥
async fn migrate_layout(app: &Host) {
    let library_dir = app.settings.read().await.storage.library_dir.clone();
    let migrated = {
        let _guard = app.download_cleanup_lock.lock().await;
        (crate::library::service::Library { db: &app.db }).migrate_layout(&library_dir).await
    };
    match migrated {
        Ok(0) => {}
        Ok(n) => {
            tracing::info!(n, "已按统一命名整理旧文件");
            app.emit(EVENT_LIBRARY_CHANGED);
        }
        Err(e) => tracing::warn!(error = %e, "整理旧文件失败"),
    }
}

async fn tick(app: &Host, state: &AppState, engine: &dyn DownloadEngine, settings: &Settings, elapsed: i64) -> crate::core::AppResult<()> {
    let downloads = Downloads { db: &state.db };
    let site_hosts: Vec<String> = settings.subscription.sites.iter().filter_map(|s| s.host()).collect();
    let sent = downloads.dispatch(engine, &state.http, &site_hosts).await?;
    let torrents = engine.torrents().await?;
    let completed = downloads.sync(&torrents).await?;
    downloads
        .add_active_time(&torrents, elapsed, i64::from(settings.subscription.stall_hours) * 3600)
        .await?;

    // 「完成后不做种」：只在任务刚完成时暂停一次，用户之后手动恢复的不再干预
    if !settings.download.seed_after_complete {
        for id in &completed {
            if let Some(hash) = downloads.get(*id).await?.info_hash {
                if let Err(e) = engine.pause(&hash).await {
                    tracing::warn!(id, error = %e, "完成后暂停做种失败");
                }
            }
        }
    }

    let switched = switch_stalled(state, engine, &downloads, settings).await? + switch_undispatchable(state, &downloads, settings).await?;

    yield_racing_slots(engine, &downloads, &torrents).await?;

    // 并行换源：旧版本先下完就留下旧版本；新版本已下完的，旧任务连同文件移除
    let mut raced = downloads.fix_races().await?;
    for id in downloads.settle_races().await? {
        raced += 1;
        if let Err(e) = crate::commands::downloads::remove_task(state, id, true).await {
            tracing::debug!(id, error = %e, "移除换源中落后的旧版本失败，下轮重试");
        }
    }

    let mut cleaned = 0;
    for id in downloads.orphaned().await? {
        match crate::commands::downloads::remove_task(state, id, true).await {
            Ok(()) => {
                cleaned += 1;
                tracing::info!(id, "移除已不再选用的旧版本任务");
            }
            Err(e) => tracing::debug!(id, error = %e, "移除旧版本任务失败，下轮重试"),
        }
    }

    let mut organized = 0;
    for id in downloads.unorganized_completed().await? {
        // 逐任务持锁，覆盖文件写入和登记；加锁前读到的任务可能已被取消追番移除
        let _guard = state.download_cleanup_lock.lock().await;
        match downloads.organize(engine, settings, id).await {
            Ok(n) => {
                organized += n;
                // 洗版：新版本已入库，再移除旧版本的任务与下载数据
                if n > 0 {
                    if let Some(release) = downloads.get(id).await?.release_id {
                        for old in downloads.replaced_by(release).await? {
                            if let Err(e) = crate::commands::downloads::remove_task(state, old, true).await {
                                tracing::warn!(id = old, error = %e, "移除被替换的旧版本任务失败");
                            }
                        }
                    }
                }
            }
            Err(e) => {
                tracing::warn!(id, error = %e, "整理到媒体库失败");
                downloads.set_organized(id, Some(&format!("整理失败：{e}"))).await?;
            }
        }
    }

    let active = torrents.iter().any(|t| t.dl_speed > 0 || t.up_speed > 0 || t.progress < 1.0);
    if sent > 0 || switched > 0 || raced > 0 || cleaned > 0 || !completed.is_empty() || active {
        app.emit(EVENT_DOWNLOADS_CHANGED);
    }
    if organized > 0 {
        app.emit(EVENT_LIBRARY_CHANGED);
    }
    Ok(())
}

/// 清理下载目录里已空的任务目录（`aninest-<资源 ID>`，删除任务时内核只删文件不删目录）
fn sweep_empty_task_dirs(download_dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(download_dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let owned = name
            .strip_prefix("aninest-")
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
        if owned && e.file_type().is_ok_and(|t| t.is_dir()) {
            // 只删空目录：非空时 remove_dir 失败，什么也不动
            let _ = std::fs::remove_dir(e.path());
        }
    }
}

/// 并行换源中的旧任务不挤占活跃下载名额：有其他任务在自动队列中等待时，把正在下载的旧任务移到队列末尾。
/// 每轮检查而非只在换源时做一次：重启后内核按加载顺序重新排队
async fn yield_racing_slots(engine: &dyn DownloadEngine, downloads: &Downloads<'_>, torrents: &[TorrentInfo]) -> crate::core::AppResult<()> {
    let racing = downloads.racing_hashes().await?;
    if racing.is_empty() {
        return Ok(());
    }
    let is_racing = |t: &TorrentInfo| racing.iter().any(|h| h.eq_ignore_ascii_case(&t.hash));
    if !torrents.iter().any(|t| t.queued && !t.finished && !is_racing(t)) {
        return Ok(());
    }
    for t in torrents
        .iter()
        .filter(|t| !t.queued && !t.finished && t.state == TorrentState::Downloading && is_racing(t))
    {
        if let Err(e) = engine.queue_bottom(&t.hash).await {
            tracing::debug!(hash = %t.hash, error = %e, "调整换源中旧任务的排队位置失败");
        }
    }
    Ok(())
}

const UNDISPATCHABLE_INTERVAL: Duration = Duration::from_secs(60);

/// 种子始终拿不到的任务（派发重试用尽）自动换成同一集的其他版本，规则与下载太慢换源相同（必要时降级）；
/// 任务从未进入内核，没有可保留的数据，直接放弃并保留为「已换源」记录。没有替代版本时保持失败，等用户处理。
async fn switch_undispatchable(state: &AppState, downloads: &Downloads<'_>, settings: &Settings) -> crate::core::AppResult<usize> {
    // 没有替代版本的任务会一直留在这里：不必每轮都查，新资源随订阅刷新才出现
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.is_some_and(|t| t.elapsed() < UNDISPATCHABLE_INTERVAL) {
            return Ok(0);
        }
        *last = Some(std::time::Instant::now());
    }
    let svc = SubscriptionService { db: &state.db };
    let mut reselect = Vec::new();
    let mut switched = 0;
    for t in downloads.undispatchable().await? {
        let (Some(sub_id), Some(release)) = (t.subscription_id, t.release_id) else {
            continue;
        };
        let sub = svc.get(sub_id).await?;
        if sub.status != "active" {
            continue;
        }
        let next = match svc.switch_target(&sub, settings, release, 0).await? {
            Switch::Keep => continue,
            Switch::To { release, reason } => Some((release, reason)),
            Switch::Reselect => None,
        };
        let note = match t.error.as_deref() {
            Some(e) if !e.is_empty() => format!("种子无法获取（{e}），已自动换源"),
            _ => "种子无法获取，已自动换源".to_owned(),
        };
        if !downloads
            .supersede_undispatchable(t.id, &note, next.as_ref().map(|(r, reason)| (*r, reason.as_str())))
            .await?
        {
            continue;
        }
        tracing::info!(id = t.id, title = %t.title, to = ?next.as_ref().map(|(r, _)| r), error = ?t.error, "种子无法获取，自动换源");
        // 替代版本刚好已被选走或忽略、或合集需要重选时，这一集没有选中的版本：按正常规则补选
        if !reselect.contains(&sub_id) {
            reselect.push(sub_id);
        }
        switched += 1;
    }
    for id in reselect {
        let sub = svc.get(id).await?;
        svc.auto_select(&sub, settings).await?;
    }
    if switched > 0 {
        state.download_notify.notify_one();
    }
    Ok(switched)
}

/// 「下载太慢」持续多久才换源：给刚开始的任务留出找节点、拿种子信息的时间，也避免速度短暂波动就换
const SLOW_GRACE_SECS: i64 = 30 * 60;

/// 下载太慢自动换源：按当前速度预计还要超过设定时长（排队中不算）、且持续一段时间的任务，
/// 换成同一集的其他版本；没有符合要求的就降级选用，一个替代版本都没有时继续下载原版本。
/// 单集换源时原任务不移除，与新版本同时下载，先下完的留下（见 [`Downloads::settle_races`]）；
/// 每集最多保留一个并行的旧任务：新版本也太慢再换时，两个里已下载少的那个移除。
async fn switch_stalled(state: &AppState, engine: &dyn DownloadEngine, downloads: &Downloads<'_>, settings: &Settings) -> crate::core::AppResult<usize> {
    let svc = SubscriptionService { db: &state.db };
    let mut reselect = Vec::new();
    let mut switched = 0;
    for t in downloads.stalled(SLOW_GRACE_SECS).await? {
        let (Some(sub_id), Some(release)) = (t.subscription_id, t.release_id) else {
            downloads.reset_slow(t.id).await?;
            continue;
        };
        let sub = svc.get(sub_id).await?;
        let target = if sub.status == "active" {
            svc.switch_target(&sub, settings, release, t.downloaded).await?
        } else {
            Switch::Keep
        };
        match &target {
            Switch::Keep => {
                // 没有可换的版本：继续下载，过一段时间再看
                downloads.reset_slow(t.id).await?;
            }
            Switch::To { release: next, reason } => {
                if !downloads.race(t.id, *next, reason).await? {
                    // 替代版本刚好已被选走或忽略：继续下载，下轮再看
                    downloads.reset_slow(t.id).await?;
                    continue;
                }
                tracing::info!(id = t.id, title = %t.title, to = next, %reason, "下载太慢，自动换源，原版本继续下载");
                for (old, _) in downloads.racers(*next).await?.into_iter().skip(1) {
                    match crate::commands::downloads::remove_task(state, old, true).await {
                        Ok(()) => tracing::info!(id = old, "并行下载的旧版本过多，移除已下载较少的一个"),
                        // 留着不影响结果：哪个版本先下完，其余的都会一并移除
                        Err(e) => tracing::warn!(id = old, error = %e, "移除并行下载的旧版本失败"),
                    }
                }
                switched += 1;
            }
            Switch::Reselect => {
                // 没有进度的合集：没有可保留的数据，直接放弃后按正常规则重选
                if let Some(hash) = &t.info_hash {
                    if let Err(e) = engine.remove(hash, true).await {
                        // 确认内核里已没有该任务才换源，否则旧任务可能继续下载，下轮再试
                        let gone = engine
                            .torrents()
                            .await
                            .is_ok_and(|list| !list.iter().any(|x| x.hash.eq_ignore_ascii_case(hash)));
                        if !gone {
                            tracing::warn!(id = t.id, error = %e, "移除下载太慢的任务失败，暂不换源");
                            continue;
                        }
                    }
                }
                downloads.supersede(t.id, "下载太慢，已自动换源", None).await?;
                tracing::info!(id = t.id, title = %t.title, "合集没有进度，放弃后重新选择");
                if !reselect.contains(&sub_id) {
                    reselect.push(sub_id);
                }
                switched += 1;
            }
        }
    }
    for id in reselect {
        let sub = svc.get(id).await?;
        svc.auto_select(&sub, settings).await?;
    }
    if switched > 0 {
        state.download_notify.notify_one();
    }
    Ok(switched)
}
