//! 下载后台循环：提交新任务、同步进度、完成后整理媒体库。

use std::time::Duration;

use super::engine::{DownloadEngine, EngineStatus, TorrentState};
use super::service::Downloads;
use crate::config::Settings;
use crate::core::host::Host;
use crate::core::policy::GateState;
use crate::core::state::AppState;
use crate::subscription::service::{SubscriptionService, Switch, SwitchMode};

pub const EVENT_DOWNLOADS_CHANGED: &str = "downloads-changed";
pub const EVENT_LIBRARY_CHANGED: &str = "library-changed";
const TICK: Duration = Duration::from_secs(2);
const PURGE_INTERVAL: Duration = Duration::from_secs(24 * 3600);
/// 定期重查保存位置是否仍可用
const STORAGE_CHECK_INTERVAL: Duration = Duration::from_secs(30);

pub fn spawn(app: Host) {
    Host::spawn(async move {
        let cancel = app.cancel_token().clone();
        {
            let state = &app;
            let _effects = state.gate.effects.read().await;
            let settings = state.settings.read().await.clone();
            if let Err(e) = state.engine.apply_settings(&settings).await {
                tracing::warn!(error = %e, "应用下载设置失败");
            }
            if let Err(e) = (crate::library::service::Library { db: &state.db })
                .recover_replacements(&settings.storage.library_dir)
                .await
            {
                tracing::warn!(error = %e, "检查中断的文件替换失败");
            }
            // 旧版本入库的文件统一改成标准命名（可重复执行，已规整的不动）；在线模式或目录未就绪时推迟到闸门打开
            if state.gate.open() {
                migrate_layout(&app).await;
            }
            // 续作归入第一季的系列目录：系列要联网解析，放到后台，不耽误下载；解析出新归属后再挪一次文件
            let bg = app.clone();
            Host::spawn(async move {
                match crate::library::series::resolve_pending(&bg.db, &bg.bangumi).await {
                    Ok(0) => {}
                    Ok(n) => {
                        tracing::info!(n, "已解析番剧所属系列");
                        let _effects = bg.gate.effects.read().await;
                        if bg.gate.open() {
                            migrate_layout(&bg).await;
                        }
                    }
                    Err(e) => tracing::warn!(error = %e, "解析番剧所属系列失败"),
                }
            });
            if state.gate.open() {
                sweep_empty_task_dirs(&settings.storage.download_dir);
            }
            if let Err(e) = (Downloads { db: &state.db }).reset_active_time().await {
                tracing::warn!(error = %e, "重置无进度计时失败");
            }
        }
        let mut last = std::time::Instant::now();
        let mut last_check: Option<std::time::Instant> = None;
        let mut seen_epoch = app.gate.epoch();
        // 启动时闸门关闭：断点任务是以暂停状态登记的，第一轮按数据库核对哪些要保持暂停、哪些可继续做种
        let mut first_hold = !app.gate.open();
        // 媒体库回收目录过期清理：启动时一次，之后每天一次
        let mut last_purge: Option<std::time::Instant> = None;
        loop {
            let state = &app;
            let _effects = state.gate.effects.read().await;
            let settings = state.settings.read().await.clone();
            if state.gate.open() && last_purge.is_none_or(|t| t.elapsed() >= PURGE_INTERVAL) {
                last_purge = Some(std::time::Instant::now());
                let library = settings.storage.library_dir.clone();
                let purge =
                    tokio::task::spawn_blocking(move || crate::library::fsutil::purge_fallback_trash(&library, crate::library::fsutil::FALLBACK_TRASH_DAYS));
                if let Ok(n @ 1..) = purge.await {
                    tracing::info!(n, "已清除过期的媒体库回收目录");
                }
            }
            drop(_effects);
            let downloads = Downloads { db: &state.db };
            // 定期重查保存位置（盘掉线、挂载变成占位目录时立即关闭自动下载）
            if settings.general.watch_mode == crate::config::WatchMode::Library
                && (last_check.is_none_or(|t| t.elapsed() >= STORAGE_CHECK_INTERVAL) || state.gate.epoch() != seen_epoch)
            {
                last_check = Some(std::time::Instant::now());
                // 正常运行时只检查挂载和目录属性，恢复前再实际写入探测文件。
                let storage = settings.storage.clone();
                let present = state.gate.open()
                    && tokio::task::spawn_blocking(move || {
                        [storage.download_dir, storage.library_dir]
                            .iter()
                            .all(|p| crate::core::policy::save_path_present(&p.join("probe")) && p.metadata().is_ok_and(|m| !m.permissions().readonly()))
                    })
                    .await
                    .unwrap_or(false);
                if !present {
                    refresh_gate(state, &settings).await;
                }
                seen_epoch = state.gate.epoch();
            }
            let effects = state.gate.effects.read().await;
            let settings = state.settings.read().await.clone();
            // 闸门由关到开（不论是谁先观察到）：补做推迟的工作
            if state.gate.take_reopened() && state.gate.open() {
                reopen(&app).await;
            }
            let open = state.gate.open();
            if open {
                // 取消追番清理任务期间，不为即将删除的订阅创建新任务
                let _guard = state.download_cleanup_lock.lock().await;
                if let Err(e) = downloads.enqueue_selected(&settings.storage.download_dir).await {
                    tracing::warn!(error = %e, "创建下载任务失败");
                }
            }
            // 两次循环之间的实际间隔（上限一分钟，系统休眠等不计入无进度时间）
            let elapsed = last.elapsed().as_secs().min(60) as i64;
            last = std::time::Instant::now();
            {
                let effects = effects;
                if matches!(state.engine.status().await, EngineStatus::Running { .. }) {
                    let result = if open {
                        match resume_policy_paused(state, state.engine.as_ref()).await {
                            Ok(_) => tick(&app, state, state.engine.as_ref(), &settings, elapsed, effects).await,
                            Err(e) => Err(e),
                        }
                    } else {
                        hold(&app, state, state.engine.as_ref(), first_hold).await
                    };
                    first_hold = false;
                    if let Err(e) = result {
                        tracing::debug!(error = %e, "下载同步失败");
                    }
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

async fn tick(
    app: &Host,
    state: &AppState,
    engine: &dyn DownloadEngine,
    settings: &Settings,
    elapsed: i64,
    effects: tokio::sync::RwLockReadGuard<'_, ()>,
) -> crate::core::AppResult<()> {
    let downloads = Downloads { db: &state.db };
    let site_hosts: Vec<String> = settings.subscription.sites.iter().filter_map(|s| s.host()).collect();
    {
        let _guard = state.download_cleanup_lock.lock().await;
        downloads.recover_interrupted_dispatch(engine).await?;
    }
    // 保存目录掉线的任务暂停（原路径恢复后由 resume_policy_paused 继续），其他目录的任务照常
    let held = downloads.pause_unavailable_paths(engine).await?;
    // 当前下载目录不可用时不派发：闸门已按当前目录检查，这里只防检查间隔内掉线
    let probe = settings.storage.download_dir.join("probe");
    let present = tokio::task::spawn_blocking(move || crate::core::policy::save_path_present(&probe))
        .await
        .unwrap_or(false);
    let epoch = state.gate.epoch();
    drop(effects);
    let sent = if present {
        downloads.dispatch_guarded(engine, &state.http, &site_hosts, Some((&state.gate, epoch))).await?
    } else {
        0
    };
    let _effects = state.gate.effects.read().await;
    if !state.gate.open() || state.gate.epoch() != epoch {
        return Ok(());
    }
    let torrents = engine.torrents().await?;
    let completed = downloads.sync(&torrents).await?;

    // 「完成后不做种」：只在任务刚完成时暂停一次，用户之后手动恢复的不再干预
    if !settings.download.seed_after_complete {
        for id in &completed {
            if let Some(hash) = downloads.get(*id).await?.info_hash
                && let Err(e) = engine.pause(&hash).await
            {
                tracing::warn!(id, error = %e, "完成后暂停做种失败");
            }
        }
    }

    if settings.download.skip_unneeded_files {
        plan_files(engine, &downloads).await?;
    }

    // 并行下载：任一来源下完即留下它，另一个来源连同文件立即移除
    let mut raced = downloads.fix_races().await?;
    for id in downloads.settle_races().await? {
        raced += 1;
        if let Err(e) = crate::commands::downloads::remove_task(state, id, true).await {
            tracing::debug!(id, error = %e, "移除并行下载中落后的来源失败，下轮重试");
        }
    }

    let mut cleaned = 0;
    for id in downloads.orphaned().await? {
        match crate::commands::downloads::remove_task(state, id, true).await {
            Ok(()) => {
                cleaned += 1;
                tracing::info!(id, "移除已不再选用的版本或多余的并行来源");
            }
            Err(e) => tracing::debug!(id, error = %e, "移除旧版本任务失败，下轮重试"),
        }
    }

    // 换源放在并行收敛之后：同一轮里刚下完的来源先定胜负，不为已经下完的一集再换源
    // 并行中零进度来源的轮换与停滞换源各自计时、互不阻塞
    let switched = switch_stalled(state, engine, &downloads, settings, elapsed).await?
        + rotate_dead_sources(state, &downloads, settings, elapsed).await?
        + switch_undispatchable(state, &downloads, settings).await?;

    // 长时间没有进度的任务让出名额（等待资源），后面排队的任务立即开始；有速度后回到队列
    let parked = downloads
        .update_parking(&torrents, settings.download.max_active_downloads as usize, elapsed)
        .await?;
    apply_extra_slots(engine, &downloads).await?;

    let mut organized = 0;
    for id in downloads.unorganized_completed().await? {
        // 逐任务持锁，覆盖文件写入和登记；加锁前读到的任务可能已被取消追番移除
        let _guard = state.download_cleanup_lock.lock().await;
        match downloads.organize(engine, settings, id).await {
            Ok(n) => {
                organized += n;
                // 洗版：新版本已入库，再移除旧版本的任务与下载数据
                if n > 0 {
                    let task = downloads.get(id).await?;
                    crate::notify::emit(crate::notify::Event::LibraryAdded {
                        anime: task.anime_title.clone().unwrap_or_else(|| task.title.clone()),
                        episode: task.episode,
                    });
                    if let Some(release) = task.release_id {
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

    let seed_stopped = {
        let _guard = state.download_cleanup_lock.lock().await;
        apply_seed_limits(engine, &downloads, settings, &torrents).await?
    };
    let active = torrents.iter().any(|t| t.dl_speed > 0 || t.up_speed > 0 || t.progress < 1.0);
    if held > 0 || sent > 0 || switched > 0 || parked > 0 || raced > 0 || cleaned > 0 || seed_stopped > 0 || !completed.is_empty() || active {
        app.emit(EVENT_DOWNLOADS_CHANGED);
    }
    if organized > 0 {
        app.emit(EVENT_LIBRARY_CHANGED);
    }
    Ok(())
}

/// 多文件任务取得元数据后决定一次要下载哪些文件：跳过附带视频和媒体库已有的集（见 [`Downloads::plan_skipped_files`]）
async fn plan_files(engine: &dyn DownloadEngine, downloads: &Downloads<'_>) -> crate::core::AppResult<()> {
    for t in downloads.unplanned().await? {
        let Some(hash) = t.info_hash.as_deref() else { continue };
        // 磁力任务尚未取得元数据时文件列表为空，下轮再看
        let files = match engine.files(hash).await {
            Ok(files) if !files.is_empty() => files,
            _ => continue,
        };
        let skip = downloads.plan_skipped_files(&t, &files).await?;
        if !skip.is_empty() {
            if let Err(e) = engine.set_skipped_files(hash, &skip).await {
                tracing::debug!(id = t.id, error = %e, "设置文件优先级失败，下轮重试");
                continue;
            }
            tracing::info!(id = t.id, skipped = skip.len(), total = files.len(), "跳过不需要的文件");
        }
        downloads.set_files_planned(t.id).await?;
    }
    Ok(())
}

/// 做种上限：分享率或做种时长达到设定值后停止做种，开启「删除下载副本」且已整理进媒体库的同时删除下载目录里的文件。
/// 每个任务只处理一次，用户之后手动继续做种的不再干预
async fn apply_seed_limits(
    engine: &dyn DownloadEngine,
    downloads: &Downloads<'_>,
    settings: &Settings,
    torrents: &[crate::downloader::engine::TorrentInfo],
) -> crate::core::AppResult<usize> {
    let d = &settings.download;
    if !d.has_seed_limit() {
        return Ok(0);
    }
    let mut stopped = 0;
    for (id, hash, organized, cleanup_pending) in downloads.seeding_tasks().await? {
        if cleanup_pending && !d.delete_after_seeding {
            downloads.cancel_seed_cleanup(id).await?;
            continue;
        }
        let Some(t) = torrents.iter().find(|t| t.hash.eq_ignore_ascii_case(&hash)) else {
            continue;
        };
        if !cleanup_pending && !seed_limit_reached(d, t) {
            continue;
        }
        let remove = d.delete_after_seeding && organized;
        let result = if remove {
            engine.remove(&hash, true).await
        } else {
            engine.pause(&hash).await
        };
        match result {
            Ok(()) => {
                downloads.set_seed_stopped(id, remove, d.delete_after_seeding && !organized).await?;
                tracing::info!(
                    id,
                    ratio = t.peers.ratio(t.total_size),
                    secs = t.peers.seeding_secs,
                    remove,
                    "已达到做种上限，停止做种"
                );
                stopped += 1;
            }
            Err(e) => tracing::warn!(id, error = %e, "达到做种上限后停止做种失败"),
        }
    }
    Ok(stopped)
}

fn seed_limit_reached(d: &crate::config::DownloadSettings, t: &crate::downloader::engine::TorrentInfo) -> bool {
    (d.seed_ratio_limit > 0.0 && t.peers.ratio(t.total_size) >= d.seed_ratio_limit)
        || (d.seed_time_limit_minutes > 0 && t.peers.seeding_secs >= i64::from(d.seed_time_limit_minutes) * 60)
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

/// 换源产生的额外来源不占用常规下载名额：同时下载的组里最早的来源受同时下载数限制，其余移出内核自动队列直接下载
/// （所有任务都在并行下载时，实际同时下载数最多为设定的两倍）。组解散后剩下的来源回到自动队列。
/// 等待资源的任务同样移出自动队列（不占名额、继续找资源），恢复后回到队列最前。
/// 每轮按任务状态对齐而非只在换源时做一次：用户暂停后继续、重启后都会恢复成自动管理
async fn apply_extra_slots(engine: &dyn DownloadEngine, downloads: &Downloads<'_>) -> crate::core::AppResult<()> {
    let extra = downloads.unmanaged_hashes().await?;
    // 只调整正在下载（含内核队列中等待）的任务：暂停、出错、已完成的保持原样
    for t in engine.torrents().await?.iter().filter(|t| t.state == TorrentState::Downloading && !t.finished) {
        let want = extra.iter().any(|h| h.eq_ignore_ascii_case(&t.hash));
        if want == t.managed
            && let Err(e) = engine.set_extra(&t.hash, want).await
        {
            tracing::debug!(hash = %t.hash, error = %e, "调整并行来源的下载名额失败");
        }
    }
    Ok(())
}

const UNDISPATCHABLE_INTERVAL: Duration = Duration::from_secs(60);

/// 坏种（种子始终拿不到，派发重试用尽）自动清理：任务记录删除、资源忽略，换成同一集符合要求的其他版本
/// （不受「每集只换一次」限制）；没有这样的版本时按正常规则重选这一集，等新资源出现。
async fn switch_undispatchable(state: &AppState, downloads: &Downloads<'_>, settings: &Settings) -> crate::core::AppResult<usize> {
    // 没有替代版本的任务会一直留在这里：不必每轮都查，新资源随订阅刷新才出现
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.library_probes.take_bad_ready() && last.is_some_and(|t| t.elapsed() < UNDISPATCHABLE_INTERVAL) {
            return Ok(0);
        }
        *last = Some(std::time::Instant::now());
    }
    let mut switched = usize::try_from(downloads.purge_bad_records().await?).unwrap_or(0);
    let svc = SubscriptionService::live(state);
    let mut reselect = Vec::new();
    for t in downloads.undispatchable().await? {
        let (Some(sub_id), Some(release)) = (t.subscription_id, t.release_id) else {
            continue;
        };
        let sub = svc.get(sub_id).await?;
        if sub.status != "active" {
            continue;
        }
        let next = match svc.switch_target(&sub, settings, release, 0, SwitchMode::BadTorrent).await? {
            Switch::To { release, reason } => Some((release, reason)),
            Switch::Testing => continue,
            Switch::Keep | Switch::Reselect => None,
        };
        if !downloads
            .discard_undispatchable(t.id, next.as_ref().map(|(r, reason)| (*r, reason.as_str())))
            .await?
        {
            continue;
        }
        tracing::info!(id = t.id, title = %t.title, to = ?next.as_ref().map(|(r, _)| r), error = ?t.error, "坏种已清理并换源");
        if next.is_none() {
            // 坏种且没有替代版本：这一集要等新资源，告诉用户
            crate::notify::emit(crate::notify::Event::DownloadFailed {
                task_id: t.id,
                anime: t.anime_title.clone().unwrap_or_else(|| t.title.clone()),
                episode: t.episode,
                reason: t.error.clone().unwrap_or_else(|| "种子无法获取，暂无可替换的版本".into()),
            });
        }
        // 替代版本刚好已被选走或忽略、没有替代版本或是合集时，这一集没有选中的版本：按正常规则补选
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

/// 零进度来源轮换：并行下载中某个来源一个监测周期（与停滞换源同一设置，默认 10 分钟）内几乎没有进度、总进度也很低时，
/// 立即换成同一集还没试过的、符合要求（含用户开启的降级档位）的版本，换下的版本资源忽略、不再尝试；
/// 直到候选版本都试过为止。正常推进的来源不受影响，也不占「每集只换一次」。
async fn rotate_dead_sources(state: &AppState, downloads: &Downloads<'_>, settings: &Settings, elapsed: i64) -> crate::core::AppResult<usize> {
    let window = i64::from(settings.subscription.switch_window_minutes) * 60;
    let svc = SubscriptionService::live(state);
    let mut rotated = 0;
    for (g, dead) in downloads.dead_sources(elapsed, window).await? {
        let t = &g.primary;
        let (Some(sub_id), Some(release)) = (t.subscription_id, t.release_id) else {
            downloads.restart_member(dead).await?;
            continue;
        };
        let sub = svc.get(sub_id).await?;
        let target = if sub.status == "active" {
            svc.switch_target(&sub, settings, release, t.downloaded, SwitchMode::DeadSource).await?
        } else {
            Switch::Keep
        };
        if target == Switch::Testing {
            continue;
        }
        let Switch::To { release: next, reason } = target else {
            // 候选都试过了：保留这个来源继续下载，下个周期再看（可能出现新资源）
            downloads.restart_member(dead).await?;
            continue;
        };
        if !downloads.race(t.id, next, &reason).await? {
            downloads.restart_member(dead).await?;
            continue;
        }
        tracing::info!(id = dead, title = %t.title, to = next, %reason, "并行来源几乎没有进度，换成其他版本");
        if let Err(e) = crate::commands::downloads::remove_task(state, dead, true).await {
            // 下载循环会按「每集最多两个来源」继续清理
            tracing::warn!(id = dead, error = %e, "移除零进度来源失败");
        }
        rotated += 1;
    }
    if rotated > 0 {
        state.download_notify.notify_one();
    }
    Ok(rotated)
}

/// 下载停滞自动换源：下载中的任务在一个监测周期内进度增加不足设定值时，追加同一集符合要求的其他版本并行下载，
/// 原来源继续下载，先下完的留下（见 [`Downloads::settle_races`]）。每集只换一次：已在并行下载的不再监测；
/// 没有符合要求的版本时不降级，继续下载原来源，下个周期再看。
async fn switch_stalled(
    state: &AppState,
    engine: &dyn DownloadEngine,
    downloads: &Downloads<'_>,
    settings: &Settings,
    elapsed: i64,
) -> crate::core::AppResult<usize> {
    let window = i64::from(settings.subscription.switch_window_minutes) * 60;
    let min_gain = f64::from(settings.subscription.switch_min_progress) / 100.0;
    let svc = SubscriptionService::live(state);
    let mut reselect = Vec::new();
    let mut switched = 0;
    for g in downloads.watch(elapsed, window, min_gain).await? {
        let t = &g.primary;
        let (Some(sub_id), Some(release)) = (t.subscription_id, t.release_id) else {
            downloads.restart_window(&g).await?;
            continue;
        };
        let sub = svc.get(sub_id).await?;
        let target = if sub.status == "active" {
            svc.switch_target(&sub, settings, release, g.primary.downloaded, SwitchMode::Stalled).await?
        } else {
            Switch::Keep
        };
        match &target {
            Switch::Testing => continue,
            Switch::Keep => {
                // 没有可换的版本：继续下载，下个周期再看
                downloads.restart_window(&g).await?;
            }
            Switch::To { release: next, reason } => {
                if !downloads.race(t.id, *next, reason).await? {
                    // 替代版本刚好已被选走或忽略：继续下载，下个周期再看
                    downloads.restart_window(&g).await?;
                    continue;
                }
                tracing::info!(id = t.id, title = %t.title, to = next, %reason, "下载停滞，追加其他版本并行下载");
                switched += 1;
            }
            Switch::Reselect => {
                // 没有进度的合集：没有可保留的数据，直接放弃后按正常规则重选
                if let Some(hash) = &t.info_hash
                    && let Err(e) = engine.remove(hash, true).await
                {
                    // 确认内核里已没有该任务才换源，否则旧任务可能继续下载，下轮再试
                    let gone = engine
                        .torrents()
                        .await
                        .is_ok_and(|list| !list.iter().any(|x| x.hash.eq_ignore_ascii_case(hash)));
                    if !gone {
                        tracing::warn!(id = t.id, error = %e, "移除停滞的任务失败，暂不换源");
                        continue;
                    }
                }
                downloads.supersede(t.id, "下载停滞，已自动换源", None).await?;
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

/// 重新检查保存位置并更新闸门，返回 (旧状态, 新状态)
pub async fn refresh_gate(state: &AppState, settings: &Settings) -> (GateState, GateState) {
    let _effects = state.gate.begin_change().await;
    let current = state.settings.read().await;
    if current.storage != settings.storage || current.general.watch_mode != settings.general.watch_mode {
        return (state.gate.state(), state.gate.state());
    }
    refresh_gate_locked(state, settings).await
}

/// 调用方持有 effects 写锁，设置和目录检查结果作为一个整体发布。
pub(crate) async fn refresh_gate_locked(state: &AppState, settings: &Settings) -> (GateState, GateState) {
    let s = settings.clone();
    let storage = tokio::task::spawn_blocking(move || crate::core::policy::check_storage(&s))
        .await
        .unwrap_or_else(|_| crate::core::policy::StorageStatus {
            ready: false,
            issues: Vec::new(),
        });
    state.gate.update(settings, storage)
}

/// 闸门重新打开（切回资源库模式、保存位置恢复）：补做推迟的重新解析与整理，再按订阅重评并补下缺集
async fn reopen(app: &Host) {
    tracing::info!("自动下载已恢复：重新解析并刷新全部订阅");
    if let Err(e) = crate::reparse_outdated(&app.db).await {
        tracing::warn!(error = %e, "重新解析资源失败");
    }
    migrate_layout(app).await;
    app.trigger_refresh();
    app.emit(EVENT_DOWNLOADS_CHANGED);
}

/// 闸门关闭时的一轮：只同步进度，把已派发且未完成的任务策略暂停（保留断点），不入队、不派发、不换源、不整理
pub(crate) async fn hold(app: &Host, state: &AppState, engine: &dyn DownloadEngine, startup: bool) -> crate::core::AppResult<()> {
    let downloads = Downloads { db: &state.db };
    let torrents = engine.torrents().await?;
    let paused = downloads.policy_pause(engine, &torrents, startup).await?;
    downloads.sync(&torrents).await?;
    if paused > 0 {
        tracing::info!(paused, "自动下载已关闭：暂停未完成的资源库任务");
        app.emit(EVENT_DOWNLOADS_CHANGED);
    }
    Ok(())
}

/// 闸门打开后恢复策略暂停的任务（用户手动暂停、已取消、已完成或被替代的不动）；
/// 保存位置不可用的任务继续暂停，等原路径恢复
async fn resume_policy_paused(state: &AppState, engine: &dyn DownloadEngine) -> crate::core::AppResult<usize> {
    let downloads = Downloads { db: &state.db };
    let mut resumed = 0;
    for (id, hash, save_path) in downloads.policy_paused().await? {
        let path = std::path::PathBuf::from(&save_path);
        let available = tokio::task::spawn_blocking(move || crate::core::policy::save_path_present(&path))
            .await
            .unwrap_or(false);
        if !available {
            continue;
        }
        // 正在被在线播放使用的同一种子：等在线会话结束再恢复，避免同一内容两处传输
        if crate::online::hash_in_use(&hash) {
            continue;
        }
        match engine.resume(&hash).await {
            Ok(()) => {
                downloads.clear_policy_pause(id).await?;
                resumed += 1;
            }
            Err(e) => tracing::debug!(id, error = %e, "恢复策略暂停的任务失败，下轮重试"),
        }
    }
    if resumed > 0 {
        tracing::info!(resumed, "已恢复因自动下载关闭而暂停的任务");
    }
    Ok(resumed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloader::engine::{PeerStats, TorrentInfo};

    #[derive(Default)]
    struct SeedOperations(std::sync::Mutex<Vec<&'static str>>);

    #[async_trait::async_trait]
    impl DownloadEngine for SeedOperations {
        async fn status(&self) -> EngineStatus {
            EngineStatus::Running { version: "test".into() }
        }
        async fn add(&self, _: crate::downloader::engine::TorrentSource<'_>, _: &std::path::Path, _: &str) -> crate::core::AppResult<String> {
            unreachable!()
        }
        async fn torrents(&self) -> crate::core::AppResult<Vec<TorrentInfo>> {
            unreachable!()
        }
        async fn files(&self, _: &str) -> crate::core::AppResult<Vec<crate::downloader::engine::TorrentFile>> {
            unreachable!()
        }
        async fn pause(&self, _: &str) -> crate::core::AppResult<()> {
            self.0.lock().unwrap().push("pause");
            Ok(())
        }
        async fn resume(&self, _: &str) -> crate::core::AppResult<()> {
            unreachable!()
        }
        async fn remove(&self, _: &str, delete_files: bool) -> crate::core::AppResult<()> {
            assert!(delete_files);
            self.0.lock().unwrap().push("remove");
            Ok(())
        }
        async fn apply_settings(&self, _: &Settings) -> crate::core::AppResult<()> {
            unreachable!()
        }
        async fn shutdown(&self) {}
    }

    #[tokio::test]
    async fn seed_cleanup_waits_for_successful_organization() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("seed.db")).await.unwrap();
        sqlx::query(
            "INSERT INTO download_task
             (id, title, torrent_url, tag, info_hash, save_path, completed_at, state, attempts)
             VALUES (1, 'Seed fixture', 'magnet:', 'fixture', 'a', 'test', CURRENT_TIMESTAMP, 'seeding', 1)",
        )
        .execute(&db)
        .await
        .unwrap();
        let downloads = Downloads { db: &db };
        let engine = SeedOperations::default();
        let mut settings = Settings::default();
        settings.download.seed_time_limit_minutes = 1;
        settings.download.delete_after_seeding = true;
        let mut torrent = seed_fixture();

        assert_eq!(
            apply_seed_limits(&engine, &downloads, &settings, std::slice::from_ref(&torrent)).await.unwrap(),
            1
        );
        let operations = || engine.0.lock().unwrap().clone();
        assert_eq!(operations(), ["pause"]);
        sqlx::query("UPDATE download_task SET state = 'completed', organized = 1, organize_error = 'temporary failure'")
            .execute(&db)
            .await
            .unwrap();
        torrent.state = TorrentState::Paused;
        assert_eq!(
            apply_seed_limits(&engine, &downloads, &settings, std::slice::from_ref(&torrent)).await.unwrap(),
            0
        );
        downloads.set_organized(1, None).await.unwrap();
        assert_eq!(
            apply_seed_limits(&engine, &downloads, &settings, std::slice::from_ref(&torrent)).await.unwrap(),
            1
        );
        assert_eq!(apply_seed_limits(&engine, &downloads, &settings, &[torrent]).await.unwrap(), 0);
        assert_eq!(operations(), ["pause", "remove"]);
    }

    fn seed_fixture() -> TorrentInfo {
        TorrentInfo {
            hash: "a".into(),
            name: "n".into(),
            tag: String::new(),
            state: TorrentState::Seeding,
            progress: 1.0,
            total_size: 1000,
            downloaded: 1000,
            dl_speed: 0,
            up_speed: 0,
            eta: None,
            save_path: String::new(),
            queued: false,
            managed: true,
            finished: true,
            peers: PeerStats {
                uploaded: 1500,
                seeding_secs: 3600,
                ..Default::default()
            },
        }
    }

    #[test]
    fn seed_limits() {
        let mut s = Settings::default();
        let t = seed_fixture();
        assert!(!seed_limit_reached(&s.download, &t), "默认不限");
        s.download.seed_ratio_limit = 2.0;
        assert!(!seed_limit_reached(&s.download, &t));
        s.download.seed_ratio_limit = 1.5;
        assert!(seed_limit_reached(&s.download, &t));
        s.download.seed_ratio_limit = 0.0;
        s.download.seed_time_limit_minutes = 61;
        assert!(!seed_limit_reached(&s.download, &t));
        s.download.seed_time_limit_minutes = 60;
        assert!(seed_limit_reached(&s.download, &t));
    }
}
