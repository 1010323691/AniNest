//! Android 应用内更新：查 GitHub Release 上的签名 APK，下载到私有缓存并校验，再交给系统安装器覆盖安装。
//! 系统安装器还会核对签名与包名，签名不同的包装不上。只在前台、并且网络许可时下载，离开前台就中断。
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::AsyncWriteExt;

use super::{ACTIVE, check_active, foreground};
use crate::core::{AppError, AppResult, host::Host};
use crate::providers::github_release::{self, AndroidRelease};

const PROGRESS_EVENT: &str = "update-progress";
const DIR: &str = "updates";

static PENDING: tokio::sync::Mutex<Option<AndroidRelease>> = tokio::sync::Mutex::const_new(None);
/// 同一时间只下载一份
static DOWNLOAD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn dir(host: &Host) -> PathBuf {
    host.paths.cache.join(DIR)
}

/// 有新版本时返回与桌面端相同结构的版本信息，并记下下载地址供安装用。
pub async fn check(host: &Host) -> AppResult<Value> {
    if !foreground() {
        return Err(AppError::Cancelled);
    }
    let release = github_release::android_release(&host.http).await?;
    let info = match &release {
        Some(r) => {
            // 顺带写入更新说明缓存：升级后离线也能显示「更新内容」
            let notes = github_release::for_version(&host.http, &r.version).await;
            json!({
                "version": r.version,
                "currentVersion": env!("CARGO_PKG_VERSION"),
                "notes": null,
                "notesI18n": notes.as_ref().and_then(|n| n.notes_json()),
                "date": notes.and_then(|n| n.date).or_else(|| r.date.clone()),
                "size": r.size,
            })
        }
        None => Value::Null,
    };
    *PENDING.lock().await = release;
    Ok(info)
}

/// 下载（已下好且校验通过就复用）并打开系统安装界面。安装器接管后本调用即返回。
pub async fn install(app: &AppHandle, host: &Host) -> AppResult<()> {
    let release = PENDING
        .lock()
        .await
        .clone()
        .ok_or_else(|| AppError::Conflict("没有待安装的更新，请先检查更新".into()))?;
    let guard = DOWNLOAD.try_lock().map_err(|_| AppError::Conflict("更新包正在下载".into()))?;
    let dir = dir(host);
    tokio::fs::create_dir_all(&dir).await?;
    let apk = dir.join(format!("AniNest-{}.apk", release.version));
    if !verified(&apk, &release).await {
        if !foreground() {
            return Err(AppError::Cancelled);
        }
        if check_active().is_err() {
            return Err(AppError::Network("网络不可用，或计费网络下未允许使用移动数据".into()));
        }
        download(app, host, &release, &apk).await?;
    }
    // 下载与校验到此结束；等待授权页返回期间不占着下载锁
    drop(guard);
    let _ = app.emit(PROGRESS_EVENT, json!({"downloaded": release.size, "total": release.size}));
    app.state::<tauri::plugin::PluginHandle<tauri::Wry>>()
        .run_mobile_plugin_async::<Value>("installApk", json!({"path": apk}))
        .await
        .map_err(|e| AppError::Platform(e.to_string()))?;
    Ok(())
}

async fn verified(apk: &Path, release: &AndroidRelease) -> bool {
    let Ok(bytes) = tokio::fs::read(apk).await else { return false };
    bytes.len() as u64 == release.size && release.sha256.as_ref().is_none_or(|h| hex(&Sha256::digest(&bytes)) == *h)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn download(app: &AppHandle, host: &Host, release: &AndroidRelease, apk: &Path) -> AppResult<()> {
    let part = apk.with_extension("part");
    let mut active = ACTIVE.subscribe();
    let result = tokio::select! {
        biased;
        _ = active.wait_for(|on| !on) => Err(AppError::Network("已离开应用或网络不可用，下载已中断，请回到应用后重试".into())),
        r = fetch(app, host, release, &part) => r,
    };
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(e);
    }
    tokio::fs::rename(&part, apk).await?;
    Ok(())
}

async fn fetch(app: &AppHandle, host: &Host, release: &AndroidRelease, part: &Path) -> AppResult<()> {
    let network = |e: reqwest::Error| AppError::Network(format!("下载更新失败：{e}"));
    let mut res = host
        .http
        .download_client()
        .get(&release.url)
        .timeout(Duration::from_secs(30 * 60))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(network)?;
    let mut file = tokio::fs::File::create(part).await?;
    let mut hasher = Sha256::new();
    let (mut downloaded, mut last) = (0u64, Instant::now());
    while let Some(chunk) = res.chunk().await.map_err(network)? {
        downloaded += chunk.len() as u64;
        if downloaded > release.size {
            return Err(AppError::Network("更新包大小与发布信息不符".into()));
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
        if last.elapsed() >= Duration::from_millis(200) {
            last = Instant::now();
            let _ = app.emit(PROGRESS_EVENT, json!({"downloaded": downloaded, "total": release.size}));
        }
    }
    file.flush().await?;
    if downloaded != release.size || release.sha256.as_ref().is_some_and(|h| hex(&hasher.finalize()) != *h) {
        return Err(AppError::Network("更新包校验失败，请重试".into()));
    }
    Ok(())
}

/// 启动时清理已装上或过期的安装包。
pub async fn cleanup(host: &Host) {
    let Ok(mut entries) = tokio::fs::read_dir(dir(host)).await else { return };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        let newer = name
            .strip_prefix("AniNest-")
            .and_then(|n| n.strip_suffix(".apk"))
            .is_some_and(|v| github_release::version_key(v) > github_release::version_key(env!("CARGO_PKG_VERSION")));
        if !newer {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}
