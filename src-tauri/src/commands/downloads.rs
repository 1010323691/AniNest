use serde::Serialize;

use crate::core::host::Host;
use crate::core::state::AppState;
use crate::core::{AppError, AppResult};
use crate::downloader::engine::{EngineStatus, NetStatus};
use crate::downloader::runner::EVENT_DOWNLOADS_CHANGED;
use crate::downloader::service::{DownloadTask, Downloads};
use crate::subscription::service::SubscriptionService;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadOverview {
    pub engine: EngineStatus,
    pub tasks: Vec<DownloadTask>,
    pub download_speed: i64,
    pub upload_speed: i64,
    /// 下载目录所在磁盘的剩余空间（字节），无法获取时为空
    pub free_space: Option<u64>,
    /// BT 监听端口与连通性；内核不可用时为空
    pub network: Option<NetStatus>,
}

pub async fn get_downloads(state: &Host) -> AppResult<DownloadOverview> {
    let mut tasks = Downloads { db: &state.db }.list().await?;
    // 连接数、做种数、tracker 状态与分享率从内核实时读取
    if let Ok(torrents) = state.engine.torrents().await {
        for t in tasks.iter_mut().filter(|t| t.attempts > 0) {
            let Some(hash) = t.info_hash.as_deref() else { continue };
            if let Some(info) = torrents.iter().find(|x| x.hash.eq_ignore_ascii_case(hash)) {
                t.ratio = Some(info.peers.ratio(info.total_size));
                t.peers = Some(info.peers.clone());
            }
        }
    }
    let dir = state.settings.read().await.storage.download_dir.clone();
    let free_space = tokio::task::spawn_blocking(move || {
        let mut p = dir.as_path();
        // 目录尚未创建时向上查找已存在的父目录
        while !p.exists() {
            p = p.parent()?;
        }
        fs4::available_space(p).ok()
    })
    .await
    .ok()
    .flatten();
    Ok(DownloadOverview {
        engine: state.engine.status().await,
        network: state.engine.net_status().await,
        download_speed: tasks.iter().map(|t| t.dl_speed).sum(),
        upload_speed: tasks.iter().map(|t| t.up_speed).sum(),
        tasks,
        free_space,
    })
}

/// 暂停任务；并行下载中的任务两个来源一起暂停
pub async fn pause_download(state: &Host, id: i64) -> AppResult<()> {
    let _effects = state.gate.begin_change().await;
    let group = Downloads { db: &state.db }.group_of(id).await?;
    let downloads = Downloads { db: &state.db };
    let mut paused = false;
    for t in group.iter().filter(|t| t.attempts > 0 && matches!(t.state.as_str(), "downloading" | "seeding")) {
        if let Some(hash) = &t.info_hash {
            state.engine.pause(hash).await?;
            downloads.record_manual_pause(t.id).await?;
            paused = true;
        }
    }
    if !paused {
        return Err(AppError::Platform("任务尚未开始".into()));
    }
    for t in &group {
        downloads.clear_policy_pause(t.id).await?;
    }
    state.download_notify.notify_one();
    state.emit(EVENT_DOWNLOADS_CHANGED);
    Ok(())
}

/// 继续下载（或继续做种）；并行下载中的任务两个来源一起继续
pub async fn resume_download(state: &Host, id: i64) -> AppResult<()> {
    let _effects = state.gate.begin_change().await;
    let _guard = state.download_cleanup_lock.lock().await;
    let downloads = Downloads { db: &state.db };
    let group = downloads.group_of(id).await?;
    // 未完成的任务继续下载属于资源库下载；已完成的继续做种不受模式限制
    if group.iter().any(|t| t.completed_at.is_none()) {
        crate::core::policy::require_library_mode(&*state.settings.read().await)?;
        for t in group.iter().filter(|t| t.completed_at.is_none()) {
            let path = std::path::PathBuf::from(&t.save_path);
            if !tokio::task::spawn_blocking(move || crate::core::policy::save_path_available(&path))
                .await
                .unwrap_or(false)
            {
                return Err(AppError::conflict_t("savePathUnavailable", "保存位置暂时不可用：请检查磁盘或挂载后再继续"));
            }
        }
    }
    if group
        .iter()
        .any(|t| t.completed_at.is_none() && t.info_hash.as_deref().is_some_and(crate::online::hash_in_use))
    {
        return Err(AppError::Platform("该资源正在在线播放，请结束播放后再试".into()));
    }
    let mut resumed = false;
    for task in group.iter().filter(|t| t.attempts > 0 && matches!(t.state.as_str(), "paused" | "completed")) {
        if let Some(hash) = &task.info_hash {
            state.engine.resume(hash).await?;
            sqlx::query(
                "UPDATE download_task SET detached=0,policy_paused=0,
                state=CASE WHEN completed_at IS NULL THEN 'downloading' ELSE 'seeding' END WHERE id=?",
            )
            .bind(task.id)
            .execute(&state.db)
            .await?;
            downloads.cancel_seed_cleanup(task.id).await?;
            resumed = true;
        }
    }
    if !resumed {
        return Err(AppError::Platform("任务尚未开始".into()));
    }
    for t in &group {
        Downloads { db: &state.db }.clear_policy_pause(t.id).await?;
    }
    state.download_notify.notify_one();
    state.emit(EVENT_DOWNLOADS_CHANGED);
    Ok(())
}

/// 并行下载中只保留这个来源：视同手动选择（锁定）这个版本，同一集的其他来源连同已下载的部分移除
pub async fn keep_download_source(state: &Host, id: i64) -> AppResult<()> {
    let _effects = state.gate.effects.read().await;
    crate::core::policy::require_library_mode(&*state.settings.read().await)?;
    // 会移除其他来源，与下载整理互斥
    let _guard = state.download_cleanup_lock.lock().await;
    keep_source(state, id).await?;
    state.download_notify.notify_one();
    state.emit(EVENT_DOWNLOADS_CHANGED);
    Ok(())
}

async fn keep_source(state: &AppState, id: i64) -> AppResult<()> {
    let downloads = Downloads { db: &state.db };
    let group = downloads.group_of(id).await?;
    let Some(release) = downloads.get(id).await?.release_id else {
        return Ok(());
    };
    let mut others = (SubscriptionService { db: &state.db }).choose_release(release, None).await?;
    others.extend(group.iter().map(|t| t.id));
    others.sort_unstable();
    others.dedup();
    for other in others.into_iter().filter(|o| *o != id) {
        remove_task(state, other, true).await?;
    }
    Ok(())
}

pub async fn retry_download(state: &Host, id: i64) -> AppResult<()> {
    let _effects = state.gate.effects.read().await;
    crate::core::policy::require_library_mode(&*state.settings.read().await)?;
    // 可能移除自动换上的版本，同样与下载整理互斥
    let _guard = state.download_cleanup_lock.lock().await;
    let downloads = Downloads { db: &state.db };
    let task = downloads.get(id).await?;
    // 已自动换源的版本：用户坚持要这个版本时，视同手动选择（锁定），并取消自动换上的版本
    if task.superseded || task.racing {
        keep_source(state, id).await?;
    }
    // 内核里仍有该任务（例如磁盘写入失败后报错）：清除内核错误并继续，不重新派发
    if let (false, Some(hash), "error") = (task.superseded, task.info_hash.as_deref(), task.state.as_str()) {
        let in_engine = state
            .engine
            .torrents()
            .await
            .is_ok_and(|list| list.iter().any(|t| t.hash.eq_ignore_ascii_case(hash)));
        if in_engine {
            if crate::online::hash_in_use(hash) {
                return Err(AppError::Platform("该资源正在在线播放，请结束播放后再试".into()));
            }
            state.engine.resume(hash).await?;
            downloads.resume_errored(id).await?;
            state.download_notify.notify_one();
            return Ok(());
        }
    }
    downloads.retry(id).await?;
    state.download_notify.notify_one();
    Ok(())
}

/// 重置一集的导入：移除这一集未完成的下载任务（含并行来源与已下载的部分），清除选源、换源与降级记录后按正常规则重新选择并下载。
/// 只影响这一集，其他集的任务不受影响。
pub async fn reset_download_episode(state: &Host, id: i64) -> AppResult<()> {
    let _effects = state.gate.effects.read().await;
    crate::core::policy::require_library_mode(&*state.settings.read().await)?;
    let _guard = state.download_cleanup_lock.lock().await;
    let downloads = Downloads { db: &state.db };
    let task = downloads.get(id).await?;
    let (true, Some(sub_id), Some(episode)) = (task.resettable, task.subscription_id, task.release_episode.or(task.episode)) else {
        return Err(AppError::conflict_t("resetOnlySingle", "只有订阅下载的单集任务可以重置"));
    };
    // 先移除并行来源再移除主任务，否则主任务删除后其他来源会转正继续下载
    let mut ids: Vec<i64> = downloads.group_of(id).await?.iter().rev().map(|t| t.id).collect();
    for t in downloads.episode_tasks(sub_id, episode).await? {
        if !ids.contains(&t.id) {
            ids.push(t.id);
        }
    }
    for t in ids {
        remove_task(state, t, true).await?;
    }
    let svc = SubscriptionService { db: &state.db };
    svc.reset_episode(sub_id, episode).await?;
    let sub = svc.get(sub_id).await?;
    if sub.status == "active" {
        let settings = state.settings.read().await.clone();
        svc.auto_select(&sub, &settings).await?;
    }
    state.download_notify.notify_one();
    state.emit(EVENT_DOWNLOADS_CHANGED);
    Ok(())
}

/// 删除任务（并行下载中的连同其他来源）。`delete_files` 为真时同时删除下载目录中的文件（媒体库中的硬链接/副本不受影响）。
pub async fn remove_download(state: &Host, id: i64, delete_files: bool) -> AppResult<()> {
    // 与下载整理互斥：避免整理写完文件后才发现任务已删除，留下未登记的媒体库文件
    let _guard = state.download_cleanup_lock.lock().await;
    // 并行下载中的任务整组删除（先删其他来源，否则主任务删除后其他来源会转正继续下载）
    let mut group = Downloads { db: &state.db }.group_of(id).await?;
    group.reverse();
    for t in group {
        remove_task(state, t.id, delete_files).await?;
    }
    state.emit(EVENT_DOWNLOADS_CHANGED);
    Ok(())
}

/// 从下载内核与任务列表中移除任务；对应资源标记为忽略，避免被重新下载。
pub async fn remove_task(state: &AppState, id: i64, delete_files: bool) -> AppResult<()> {
    let task = Downloads { db: &state.db }.get(id).await?;
    // 已提交给内核的任务必须先从内核移除，否则内核恢复后会在后台继续下载
    if task.attempts > 0
        && let Some(hash) = &task.info_hash
    {
        if !matches!(state.engine.status().await, EngineStatus::Running { .. }) {
            return Err(AppError::conflict_t("engineDownRemove", "下载内核未运行，暂时无法删除该任务"));
        }
        match state.engine.remove(hash, delete_files).await {
            Ok(()) => {}
            // 内核中已不存在（例如之前已被移除）时继续删除记录
            Err(e)
                if state
                    .engine
                    .torrents()
                    .await
                    .is_ok_and(|list| !list.iter().any(|t| t.hash.eq_ignore_ascii_case(hash))) =>
            {
                tracing::debug!(error = %e, "内核中已无该任务");
            }
            Err(e) => return Err(e),
        }
    }
    Downloads { db: &state.db }.remove(id).await?;
    Ok(())
}
