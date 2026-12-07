//! 自动更新：读 GitHub Releases 里最新一版的 `latest.json`（端点与公钥见 tauri.conf.json），
//! 下载后用公钥校验签名，校验不过不会安装。更新说明取 GitHub Release 正文（见 `providers::github_release`）。检查与安装都由前端发起，用户点了「立即更新」才下载。

use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};
use url::Url;

use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::providers::github_release;

/// 下载进度事件，载荷为 [`Progress`]
pub const PROGRESS_EVENT: &str = "update-progress";

/// 最近一次检查到的新版本，安装时直接用它，避免检查与安装之间版本对不上
#[derive(Default)]
pub struct PendingUpdate(tokio::sync::Mutex<Option<Update>>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    version: String,
    current_version: String,
    /// latest.json 里的 notes（旧版清单才有）
    notes: Option<String>,
    /// 分语言的更新说明 {"zh-CN": [...], "en-US": [...]}：取自 GitHub Release 正文，旧版清单回退到 notes_i18n
    notes_i18n: Option<serde_json::Value>,
    /// 发布时间（RFC 3339）
    date: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    downloaded: u64,
    total: Option<u64>,
}

fn network(prefix: &str, e: tauri_plugin_updater::Error) -> AppError {
    AppError::Network(format!("{prefix}：{e}"))
}

/// 与其他联网请求一样走设置里的代理（中国大陆直连 GitHub 常常很慢）；没设代理时用系统代理。
async fn updater(app: &AppHandle, host: Option<&Host>) -> AppResult<tauri_plugin_updater::Updater> {
    let proxy = match host {
        Some(h) => h.settings.read().await.network.proxy_url.clone(),
        None => String::new(),
    };
    let mut builder = app.updater_builder().timeout(Duration::from_secs(60));
    if !proxy.is_empty() {
        let url = Url::parse(&proxy).map_err(|e| AppError::validation("network.proxyUrl", format!("代理地址无效：{e}")))?;
        builder = builder.proxy(url);
    }
    builder.build().map_err(|e| AppError::Platform(format!("更新组件初始化失败：{e}")))
}

/// 有新版本时返回版本信息，并记下这个版本供 [`install`] 使用。
pub async fn check(app: &AppHandle, host: Option<&Host>) -> AppResult<Option<UpdateInfo>> {
    let update = updater(app, host).await?.check().await.map_err(|e| network("检查更新失败", e))?;
    let info = match &update {
        Some(u) => {
            if host.is_some() {
                crate::notify::emit(crate::notify::Event::UpdateAvailable { version: u.version.clone() });
            }
            // 本地模式同时写入缓存：升级后离线也能显示「更新内容」
            let release = match host {
                Some(h) => github_release::for_version(&h.http, &u.version).await,
                None => None,
            };
            Some(UpdateInfo {
                version: u.version.clone(),
                current_version: u.current_version.clone(),
                notes: u.body.clone().filter(|s| !s.trim().is_empty()),
                notes_i18n: release
                    .as_ref()
                    .and_then(|r| r.notes_json())
                    .or_else(|| u.raw_json.get("notes_i18n").filter(|v| v.is_object()).cloned()),
                date: release
                    .and_then(|r| r.date)
                    .or_else(|| u.raw_json.get("pub_date").and_then(|v| v.as_str()).map(str::to_owned)),
            })
        }
        None => None,
    };
    *app.state::<PendingUpdate>().0.lock().await = update;
    Ok(info)
}

/// 下载并安装上次检查到的新版本，成功后应用会重启到新版本，本函数不会返回成功。
pub async fn install(app: &AppHandle, host: Option<&Host>) -> AppResult<()> {
    let update = app
        .state::<PendingUpdate>()
        .0
        .lock()
        .await
        .clone()
        .ok_or_else(|| AppError::Conflict("没有待安装的更新，请先检查更新".into()))?;

    let mut downloaded = 0u64;
    let mut last_emit: Option<Instant> = None;
    let bytes = update
        .download(
            |chunk, total| {
                downloaded += chunk as u64;
                // 每 200ms 报一次，避免事件刷屏
                if last_emit.is_none_or(|t| t.elapsed() >= Duration::from_millis(200)) {
                    last_emit = Some(Instant::now());
                    let _ = app.emit(PROGRESS_EVENT, Progress { downloaded, total });
                }
            },
            || {},
        )
        .await
        .map_err(|e| network("下载更新失败", e))?;
    let _ = app.emit(
        PROGRESS_EVENT,
        Progress {
            downloaded,
            total: Some(downloaded),
        },
    );
    tracing::info!(version = %update.version, "更新包已下载并通过签名校验，开始安装");

    // Windows：安装程序启动后插件会直接结束进程（不走正常退出流程），所以先保存播放断点、关下载内核与数据库；
    // 之后安装失败也只能重启回旧版本。
    #[cfg(windows)]
    {
        if let Some(h) = host {
            super::desktop::shutdown_once(h).await;
        }
        if let Err(e) = update.install(&bytes) {
            tracing::error!(error = %e, "启动安装程序失败，重启回当前版本");
        }
        app.restart();
    }
    // macOS：替换应用包后重启，重启时走正常退出流程
    #[cfg(not(windows))]
    {
        let _ = host;
        update.install(&bytes).map_err(|e| AppError::Platform(format!("安装更新失败：{e}")))?;
        app.restart();
    }
}
