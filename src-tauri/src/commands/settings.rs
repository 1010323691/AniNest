use std::path::Path;
use std::sync::atomic::Ordering;

use serde_json::Value;

use crate::config::{Settings, apply_patch, save_settings, secret};
use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::providers::http::{Http, HttpConfiguration};

/// 宿主设置变化（业务模式等）：连接同一宿主的其他客户端据此重新读取
pub const EVENT_SETTINGS_CHANGED: &str = "settings-changed";

pub async fn get_settings(state: &Host) -> AppResult<Settings> {
    Ok(secret::redacted(&*state.settings.read().await))
}

/// 局部更新：前端只提交改动的字段，在后端写锁内合并，避免并发保存互相覆盖。
pub async fn update_settings(state: &Host, patch: Value) -> AppResult<Settings> {
    let _effects = state.gate.begin_change().await;
    let mut guard = state.settings.write().await;
    let mut next = apply_patch(&guard, &patch)?;
    // 界面拿到的是掩码，原样提交回来表示密码不变
    next.network.proxy_url = secret::unmask(&next.network.proxy_url, &guard.network.proxy_url);
    secret::unmask_notification(&mut next, &guard);
    let mut next = next.normalized()?;
    crate::core::maintenance::track_verbose(&guard, &mut next, crate::core::maintenance::now_secs());
    apply(state, &mut guard, next).await.map(|s| secret::redacted(&s))
}

/// 由用户粘贴的链接识别资源站（只识别，不保存）
pub async fn detect_site(state: &Host, input: String) -> AppResult<crate::providers::sites::DetectedSite> {
    state.sites.detect(&input).await
}

/// 设置页「测试」按钮：向指定渠道发一条测试消息
pub async fn test_notification(state: &Host, channel: crate::notify::Channel) -> AppResult<()> {
    crate::notify::test(state, channel).await
}

pub async fn reset_settings(state: &Host) -> AppResult<Settings> {
    let _effects = state.gate.begin_change().await;
    let mut guard = state.settings.write().await;
    // 目录不变时保留已确认状态：重置设置不应让在用的默认目录变成「未确认」而关闭自动下载
    let mut next = Settings::default();
    next.storage.dirs_confirmed = guard.storage.dirs_confirmed;
    apply(state, &mut guard, next).await.map(|s| secret::redacted(&s))
}

/// 用独占创建的临时文件测试目录可写，只删除本次自己创建的文件（不会碰到用户已有的同名文件）
fn ensure_writable(field: &str, dir: &Path) -> AppResult<()> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let probe = dir.join(format!(".aninest-write-test-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::OpenOptions::new().write(true).create_new(true).open(&probe))
        .and_then(|f| {
            drop(f);
            std::fs::remove_file(&probe)
        })
        .map_err(|e| AppError::validation_t(field, "dirNotWritable", &[("detail", e.to_string())], format!("目录无法写入：{e}")))
}

/// 显式保存目录即确认保存位置（在线追番模式下可以先不配置目录）
fn normalize_storage(guard: &Settings, next: &mut Settings) {
    if guard.storage.download_dir != next.storage.download_dir || guard.storage.library_dir != next.storage.library_dir {
        next.storage.dirs_confirmed = true;
    }
}

pub(super) fn prepare(_state: &Host, guard: &Settings, next: &Settings) -> AppResult<Option<HttpConfiguration>> {
    if guard.storage.download_dir != next.storage.download_dir {
        #[cfg(feature = "desktop")]
        crate::core::path_guard::validate_local_business_path("storage.downloadDir", &next.storage.download_dir, &_state.paths.root)?;
        super::app::ensure_browsable("storage.downloadDir", &next.storage.download_dir)?;
        ensure_writable("storage.downloadDir", &next.storage.download_dir)?;
    }
    if guard.storage.library_dir != next.storage.library_dir {
        #[cfg(feature = "desktop")]
        crate::core::path_guard::validate_local_business_path("storage.libraryDir", &next.storage.library_dir, &_state.paths.root)?;
        super::app::ensure_browsable("storage.libraryDir", &next.storage.library_dir)?;
        ensure_writable("storage.libraryDir", &next.storage.library_dir)?;
    }
    // 只确认建议路径（不改路径）时同样要能写入
    let dirs_changed = guard.storage.download_dir != next.storage.download_dir || guard.storage.library_dir != next.storage.library_dir;
    if next.storage.dirs_confirmed && !guard.storage.dirs_confirmed && !dirs_changed {
        #[cfg(feature = "desktop")]
        {
            crate::core::path_guard::validate_local_business_path("storage.downloadDir", &next.storage.download_dir, &_state.paths.root)?;
            crate::core::path_guard::validate_local_business_path("storage.libraryDir", &next.storage.library_dir, &_state.paths.root)?;
        }
        ensure_writable("storage.libraryDir", &next.storage.library_dir)?;
        ensure_writable("storage.downloadDir", &next.storage.download_dir)?;
    }
    (guard.network != next.network).then(|| Http::prepare(&next.network)).transpose()
}

/// 顺序：先做不产生副作用的校验，再落库，最后应用运行时变更。
/// 开机启动这类外部副作用失败时回滚已保存的设置，保证返回失败时系统、内存与数据库一致。
async fn apply(state: &Host, guard: &mut Settings, mut next: Settings) -> AppResult<Settings> {
    normalize_storage(guard, &mut next);
    let network = prepare(state, guard, &next)?;
    let mode_changed = guard.general.watch_mode != next.general.watch_mode;
    if mode_changed {
        // 切换开始先关闭新派发入口：持久化与目录检查完成后再按结果打开
        state.gate.close_for_switch(crate::core::policy::decide(next.general.watch_mode, false));
    }
    if let Err(e) = save_settings(&state.db, &next).await {
        if mode_changed {
            // 保存失败回到旧的有效状态
            crate::downloader::runner::refresh_gate_locked(state, guard).await;
        }
        return Err(e);
    }
    if guard.general.launch_at_login != next.general.launch_at_login
        && let Err(e) = state.platform().set_launch_at_login(next.general.launch_at_login)
    {
        if let Err(re) = save_settings(&state.db, guard).await {
            tracing::error!(error = %re, "回滚设置失败");
        }
        if mode_changed {
            crate::downloader::runner::refresh_gate_locked(state, guard).await;
        }
        return Err(e);
    }
    Ok(publish(state, guard, next, network).await)
}

pub(super) async fn publish(state: &Host, guard: &mut Settings, next: Settings, network: Option<HttpConfiguration>) -> Settings {
    let download_changed =
        guard.download != next.download || guard.storage.download_dir != next.storage.download_dir || guard.network.proxy_url != next.network.proxy_url;
    let source_changed = guard.subscription.source != next.subscription.source || guard.subscription.sites != next.subscription.sites;
    let mode_changed = guard.general.watch_mode != next.general.watch_mode;
    let dirs_changed = guard.storage.download_dir != next.storage.download_dir || guard.storage.library_dir != next.storage.library_dir;
    if let Some(network) = network {
        state.http.install(network);
    }
    if guard.network.proxy_url != next.network.proxy_url {
        state.bangumi.set_official_reachable(true);
    }
    if guard.diagnostics.log_level != next.diagnostics.log_level
        && let Err(e) = state.log.set_level(next.diagnostics.log_level)
    {
        tracing::warn!(error = %e, "切换日志级别失败");
    }
    if guard.general.language != next.general.language {
        state.platform().set_language(next.general.language);
    }
    let guard_storage_confirmed = guard.storage.dirs_confirmed;
    *guard = next.clone();
    state.minimize_to_tray.store(next.general.minimize_to_tray, Ordering::Relaxed);
    tracing::info!("设置已更新");

    if download_changed && let Err(e) = state.engine.apply_settings(&next).await {
        tracing::warn!(error = %e, "同步下载设置失败");
    }
    if mode_changed || dirs_changed || next.storage.dirs_confirmed != guard_storage_confirmed {
        let (prev, now) = crate::downloader::runner::refresh_gate_locked(state, &next).await;
        tracing::info!(mode = ?next.general.watch_mode, ?prev, ?now, "业务模式或保存位置已更新");
        if !state.gate.open()
            && matches!(state.engine.status().await, crate::downloader::engine::EngineStatus::Running { .. })
            && let Err(e) = crate::downloader::runner::hold(state, state, state.engine.as_ref(), false).await
        {
            tracing::warn!(error=%e,"暂停资源库任务失败，下载循环会重试");
        }
        state.download_notify.notify_one();
        state.emit(EVENT_SETTINGS_CHANGED);
        state.emit(crate::downloader::runner::EVENT_DOWNLOADS_CHANGED);
    }
    if source_changed {
        state.trigger_refresh();
    }
    next
}

/// 业务模式与自动下载状态：界面据此显示模式、保存位置是否就绪与需要配置的项。
/// 旧版服务端没有这个命令（返回未找到），界面据此判断不支持在线追番
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchStatus {
    pub watch_mode: crate::config::WatchMode,
    pub gate: crate::core::policy::GateState,
    pub auto_download: bool,
    pub storage: crate::core::policy::StorageStatus,
    /// 支持在线追番（本宿主的构建包含下载内核与媒体服务）
    pub online_supported: bool,
    /// 已添加 / 已启用的资源站数量（在线点播前提示「尚未添加资源站」「资源站均已停用」）
    pub sites: usize,
    pub enabled_sites: usize,
}

pub async fn get_watch_status(state: &Host) -> AppResult<WatchStatus> {
    let settings = state.settings.read().await.clone();
    // 在线模式不定期唤醒媒体盘。切回资源库时发布设置会重新探测。
    if settings.general.watch_mode == crate::config::WatchMode::Library {
        crate::downloader::runner::refresh_gate(state, &settings).await;
    }
    let online_supported = cfg!(feature = "media") && matches!(state.engine.status().await, crate::downloader::engine::EngineStatus::Running { .. });
    let settings = state.settings.read().await;
    Ok(WatchStatus {
        watch_mode: settings.general.watch_mode,
        gate: state.gate.state(),
        auto_download: state.gate.open(),
        storage: state.gate.storage(),
        online_supported,
        sites: settings.subscription.sites.len(),
        enabled_sites: settings.subscription.sites.iter().filter(|s| s.enabled).count(),
    })
}
