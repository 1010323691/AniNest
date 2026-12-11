use std::path::Path;
use std::sync::atomic::Ordering;

use serde_json::Value;

use crate::config::{Settings, apply_patch, save_settings, secret};
use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::providers::http::{Http, HttpConfiguration};

pub async fn get_settings(state: &Host) -> AppResult<Settings> {
    Ok(secret::redacted(&*state.settings.read().await))
}

/// 局部更新：前端只提交改动的字段，在后端写锁内合并，避免并发保存互相覆盖。
pub async fn update_settings(state: &Host, patch: Value) -> AppResult<Settings> {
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
    let mut guard = state.settings.write().await;
    apply(state, &mut guard, Settings::default()).await.map(|s| secret::redacted(&s))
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
    (guard.network != next.network).then(|| Http::prepare(&next.network)).transpose()
}

async fn apply(state: &Host, guard: &mut Settings, next: Settings) -> AppResult<Settings> {
    let network = prepare(state, guard, &next)?;
    save_settings(&state.db, &next).await?;
    if guard.general.launch_at_login != next.general.launch_at_login
        && let Err(e) = state.platform().set_launch_at_login(next.general.launch_at_login)
    {
        if let Err(re) = save_settings(&state.db, guard).await {
            tracing::error!(error = %re, "回滚设置失败");
        }
        return Err(e);
    }
    Ok(publish(state, guard, next, network).await)
}

pub(super) async fn publish(state: &Host, guard: &mut Settings, next: Settings, network: Option<HttpConfiguration>) -> Settings {
    let download_changed =
        guard.download != next.download || guard.storage.download_dir != next.storage.download_dir || guard.network.proxy_url != next.network.proxy_url;
    let source_changed = guard.subscription.source != next.subscription.source || guard.subscription.sites != next.subscription.sites;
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
    *guard = next.clone();
    state.minimize_to_tray.store(next.general.minimize_to_tray, Ordering::Relaxed);
    tracing::info!("设置已更新");

    if download_changed && let Err(e) = state.engine.apply_settings(&next).await {
        tracing::warn!(error = %e, "同步下载设置失败");
    }
    if source_changed {
        state.trigger_refresh();
    }
    next
}
