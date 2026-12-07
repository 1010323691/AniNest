//! 桌面版入口：Tauri 窗口 + 托盘 + 双运行模式（Local Mode / Remote Mode）。
//!
//! - **Local Mode（本地一体模式）**：启动完整本地 `Host`（SQLite、libtorrent、调度器、本机媒体服务、mpv），与旧版完全兼容。
//! - **Remote Mode（远程客户端模式）**：不启动任何本地业务后端，不打开本地数据库，仅运行 `RemoteClient` + SSE 桥接 + 本机媒体流代理，
//!   使用独立的 `<data_root>/remote/` 目录与系统钥匙串命名空间。
//! - **Pending（全新安装未选模式）**：不创建本地数据库，等待用户在引导界面选择运行模式。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;

use super::remote::{self, ConnectionState, RemoteClient};
use super::{autostart, tray, updater, window};
use crate::commands::app::{Location, location_path};
use crate::config::{LogLevel, secret};
use crate::core::host::{Host, Platform};
use crate::core::logging::LogHandle;
use crate::core::mode::{BootstrapConfig, ClientPrefs, RemoteProfile, RunMode};
use crate::core::paths::{AppPaths, RemotePaths};
use crate::core::state::AppState;
use crate::core::{AppError, AppResult, logging};

/// 项目主页（「更新内容」弹窗里的求 Star 按钮）
const REPO_URL: &str = "https://github.com/1010323691/AniNest";

/// 关闭本地播放器（保存断点）、下载内核与数据库，只做一次：
/// 安装更新或切换模式前会提前关闭，之后退出事件不再重复关闭。
pub(super) async fn shutdown_once(host: &Host) {
    static DONE: AtomicBool = AtomicBool::new(false);
    if !DONE.swap(true, Ordering::SeqCst) {
        host.shutdown().await;
    }
}

struct Desktop(AppHandle);

impl Platform for Desktop {
    fn emit(&self, event: &'static str) {
        let _ = self.0.emit(event, ());
    }

    fn set_launch_at_login(&self, enabled: bool) -> AppResult<()> {
        autostart::set_enabled(&self.0, enabled)
    }

    fn system_notify(&self, title: &str, body: &str) -> AppResult<()> {
        use tauri_plugin_notification::NotificationExt;
        self.0
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show()
            .map_err(|e| AppError::Platform(format!("系统通知失败：{e}")))
    }

    fn set_language(&self, language: crate::config::Language) {
        if let Err(e) = tray::set_language(&self.0, language) {
            tracing::warn!(error = %e, "切换托盘菜单语言失败");
        }
    }
}

struct RemoteRuntime {
    client: Arc<RemoteClient>,
    media_base: String,
    cancel: CancellationToken,
    paths: RemotePaths,
    _log: Option<LogHandle>,
}

enum RuntimeKind {
    Pending { _log: Option<LogHandle> },
    Local(Host),
    Remote(RemoteRuntime),
}

struct DesktopState {
    paths: AppPaths,
    bootstrap: RwLock<BootstrapConfig>,
    minimize_to_tray: AtomicBool,
    runtime: RuntimeKind,
}

impl DesktopState {
    fn local_host(&self) -> Option<&Host> {
        match &self.runtime {
            RuntimeKind::Local(h) => Some(h),
            _ => None,
        }
    }

    fn remote(&self) -> Option<&RemoteRuntime> {
        match &self.runtime {
            RuntimeKind::Remote(r) => Some(r),
            _ => None,
        }
    }

    async fn shutdown(&self) {
        match &self.runtime {
            RuntimeKind::Local(h) => shutdown_once(h).await,
            RuntimeKind::Remote(r) => r.cancel.cancel(),
            RuntimeKind::Pending { .. } => {}
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeContextDto {
    is_desktop_shell: bool,
    mode: &'static str,
    active_profile: Option<RemoteProfile>,
    connection_state: Option<ConnectionState>,
    server_version: Option<String>,
    prefs: ClientPrefs,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModeSwitchReadiness {
    active_downloads: i64,
    can_switch: bool,
    warnings: Vec<String>,
}

/// 以系统实际的开机启动状态为准（用户可能在系统设置中修改过）。
fn sync_autostart_local(app: &AppHandle, state: &AppState) {
    let Some(actual) = autostart::is_enabled(app) else { return };
    let mut settings = state.settings.blocking_write();
    if settings.general.launch_at_login != actual {
        settings.general.launch_at_login = actual;
        let snapshot = settings.clone();
        drop(settings);
        if let Err(e) = tauri::async_runtime::block_on(crate::config::save_settings(&state.db, &snapshot)) {
            tracing::warn!(error = %e, "同步开机启动状态失败");
        }
    }
}

/// 弹出系统目录选择框；用户取消时返回 `None`。
async fn pick_directory(app: &AppHandle, title: String, initial: Option<PathBuf>) -> AppResult<Option<PathBuf>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file().set_title(title);
    if let Some(dir) = initial.filter(|p| p.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    dialog.pick_folder(move |picked| {
        let _ = tx.send(picked);
    });
    let picked = rx.await.map_err(|_| AppError::Cancelled)?;
    picked
        .map(|p| p.into_path().map_err(|e| AppError::Platform(format!("无效的目录：{e}"))))
        .transpose()
}

/// 弹出「另存为」并写入文本（网页版由浏览器下载，不走这里）；取消时返回 None
async fn save_text_file(app: &AppHandle, title: String, file_name: String, contents: String) -> AppResult<Option<PathBuf>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(title)
        .set_file_name(file_name)
        .add_filter("JSON", &["json"])
        .save_file(move |picked| {
            let _ = tx.send(picked);
        });
    let Some(picked) = rx.await.map_err(|_| AppError::Cancelled)? else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|e| AppError::Platform(format!("无效的路径：{e}")))?;
    tokio::fs::write(&path, contents).await?;
    Ok(Some(path))
}

/// 系统「另存为」对话框；用户取消时返回 `None`
async fn pick_save_path(app: &AppHandle, title: String, default_name: String) -> AppResult<Option<PathBuf>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file().set_title(title).set_file_name(default_name);
    if let Some(dir) = dirs::download_dir().or_else(dirs::home_dir) {
        dialog = dialog.set_directory(dir);
    }
    dialog.save_file(move |picked| {
        let _ = tx.send(picked);
    });
    let picked = rx.await.map_err(|_| AppError::Cancelled)?;
    picked
        .map(|p| p.into_path().map_err(|e| AppError::Platform(format!("无效的路径：{e}"))))
        .transpose()
}

/// 系统「打开文件」对话框（导入用，只看 JSON）
async fn pick_open_path(app: &AppHandle, title: String) -> AppResult<Option<PathBuf>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().set_title(title).add_filter("JSON", &["json"]).pick_file(move |picked| {
        let _ = tx.send(picked);
    });
    let picked = rx.await.map_err(|_| AppError::Cancelled)?;
    picked
        .map(|p| p.into_path().map_err(|e| AppError::Platform(format!("无效的路径：{e}"))))
        .transpose()
}

fn arg<T: serde::de::DeserializeOwned>(args: &Value, key: &str) -> AppResult<T> {
    Ok(serde_json::from_value(args.get(key).cloned().unwrap_or(Value::Null))?)
}

fn opt_arg<T: serde::de::DeserializeOwned>(args: &Value, key: &str) -> AppResult<Option<T>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(serde_json::from_value(v.clone())?)),
    }
}

async fn runtime_context(desktop: &DesktopState) -> RuntimeContextDto {
    let boot = desktop.bootstrap.read().await;
    let mode = match &desktop.runtime {
        RuntimeKind::Pending { .. } => "pending",
        RuntimeKind::Local(_) => "local",
        RuntimeKind::Remote(_) => "remote",
    };
    let (connection_state, server_version) = match &desktop.runtime {
        RuntimeKind::Remote(r) => (Some(r.client.state().await), r.client.server_version().await),
        _ => (None, None),
    };
    RuntimeContextDto {
        is_desktop_shell: true,
        mode,
        active_profile: boot.active_profile().cloned(),
        connection_state,
        server_version,
        prefs: boot.prefs.clone(),
    }
}

async fn check_mode_switch_readiness(desktop: &DesktopState) -> AppResult<ModeSwitchReadiness> {
    let Some(host) = desktop.local_host() else {
        return Ok(ModeSwitchReadiness {
            active_downloads: 0,
            can_switch: true,
            warnings: Vec::new(),
        });
    };
    let active_downloads: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM download_task WHERE organized = 0 AND superseded = 0 AND state IN ('downloading', 'queued', 'checking', 'moving')",
    )
    .fetch_one(&host.db)
    .await
    .unwrap_or(0);
    let mut warnings = Vec::new();
    if active_downloads > 0 {
        warnings.push(format!(
            "本地当前有 {active_downloads} 个下载或整理任务正在进行，切换模式将暂停本地下载内核并重启应用"
        ));
    }
    Ok(ModeSwitchReadiness {
        active_downloads,
        can_switch: true,
        warnings,
    })
}

#[tauri::command]
async fn api(app: AppHandle, desktop: tauri::State<'_, DesktopState>, cmd: String, args: Value) -> AppResult<Value> {
    // 1. 应用级通用命令（Pending / Local / Remote 均可用）
    match cmd.as_str() {
        "get_runtime_context" => return Ok(serde_json::to_value(runtime_context(&desktop).await)?),
        "get_bootstrap_config" => return Ok(serde_json::to_value(desktop.bootstrap.read().await.clone())?),
        "save_client_prefs" => {
            let patch: Value = arg(&args, "prefs")?;
            let next_prefs = {
                let mut boot = desktop.bootstrap.write().await;
                let mut v = serde_json::to_value(&boot.prefs)?;
                if let (Value::Object(dst), Value::Object(src)) = (&mut v, patch) {
                    for (k, val) in src {
                        dst.insert(k, val);
                    }
                }
                let next: ClientPrefs = serde_json::from_value(v)?;
                if boot.prefs.launch_at_login != next.launch_at_login {
                    autostart::set_enabled(&app, next.launch_at_login)?;
                }
                if boot.prefs.language != next.language {
                    let _ = tray::set_language(&app, next.language);
                }
                boot.prefs = next.clone();
                boot.save_atomic(&desktop.paths.bootstrap_file())?;
                next
            };
            desktop.minimize_to_tray.store(next_prefs.minimize_to_tray, Ordering::Relaxed);
            if let Some(host) = desktop.local_host() {
                host.minimize_to_tray.store(next_prefs.minimize_to_tray, Ordering::Relaxed);
            }
            return Ok(serde_json::to_value(next_prefs)?);
        }
        "save_remote_profile" => {
            let id: Option<String> = opt_arg(&args, "id")?;
            let name: String = arg(&args, "name")?;
            let url: String = arg(&args, "url")?;
            let set_active: bool = opt_arg(&args, "setActive")?.unwrap_or(false);
            let (profile, url_changed, should_reload_remote) = {
                let mut boot = desktop.bootstrap.write().await;
                let prev_url = id.as_deref().and_then(|eid| boot.profiles.iter().find(|p| p.id == eid).map(|p| p.url.clone()));
                let profile = boot.upsert_profile(id, name, url)?;
                let url_changed = prev_url.as_deref().is_some_and(|old| old != profile.url);
                if set_active || boot.active_profile_id.is_none() {
                    boot.active_profile_id = Some(profile.id.clone());
                }
                boot.save_atomic(&desktop.paths.bootstrap_file())?;
                let reload = boot.active_profile_id.as_deref() == Some(profile.id.as_str());
                (profile, url_changed, reload)
            };
            // 修改服务端地址时清理原地址的会话令牌，防止向新地址泄露旧 Cookie
            if url_changed {
                let _ = secret::store_remote_session(&profile.id, None);
            }
            if should_reload_remote {
                if let Some(r) = desktop.remote() {
                    r.client.set_profile(Some(profile.clone())).await;
                    let _ = r.client.probe_active().await;
                }
            }
            return Ok(serde_json::to_value(profile)?);
        }
        "delete_remote_profile" => {
            let id: String = arg(&args, "id")?;
            let next_active = {
                let mut boot = desktop.bootstrap.write().await;
                if !boot.delete_profile(&id) {
                    return Err(AppError::NotFound);
                }
                boot.save_atomic(&desktop.paths.bootstrap_file())?;
                boot.active_profile().cloned()
            };
            // 删除连接配置时同步清理系统钥匙串中的会话凭据
            let _ = secret::store_remote_session(&id, None);
            if let Some(r) = desktop.remote() {
                r.client.set_profile(next_active).await;
                let _ = r.client.probe_active().await;
            }
            return Ok(Value::Null);
        }
        "select_remote_profile" => {
            let id: String = arg(&args, "id")?;
            let profile = {
                let mut boot = desktop.bootstrap.write().await;
                let found = boot.profiles.iter().find(|p| p.id == id).cloned().ok_or(AppError::NotFound)?;
                boot.active_profile_id = Some(id);
                boot.save_atomic(&desktop.paths.bootstrap_file())?;
                found
            };
            if let Some(r) = desktop.remote() {
                r.client.set_profile(Some(profile.clone())).await;
                let _ = r.client.probe_active().await;
            }
            return Ok(serde_json::to_value(profile)?);
        }
        "test_remote_connection" => {
            let url: String = arg(&args, "url")?;
            let profile_id: Option<String> = opt_arg(&args, "profileId")?;
            // 仅当规范化 URL 与该已保存配置原地址一致时才携带其会话 Cookie，避免向新地址泄露旧凭据
            let matched_profile_id = match (profile_id.as_deref(), crate::core::mode::normalize_server_url(&url).ok()) {
                (Some(pid), Some(norm)) => {
                    let boot = desktop.bootstrap.read().await;
                    boot.profiles.iter().any(|p| p.id == pid && p.url == norm).then(|| pid.to_owned())
                }
                _ => None,
            };
            let res = if let Some(r) = desktop.remote() {
                r.client.test_connection(&url, matched_profile_id.as_deref()).await
            } else {
                let tmp = RemoteClient::new(None, |_| {})?;
                tmp.test_connection(&url, matched_profile_id.as_deref()).await
            };
            return Ok(serde_json::to_value(res)?);
        }
        "check_mode_switch_readiness" => {
            return Ok(serde_json::to_value(check_mode_switch_readiness(&desktop).await?)?);
        }
        "switch_run_mode" => {
            let target_mode: RunMode = arg(&args, "targetMode")?;
            let profile_id: Option<String> = opt_arg(&args, "profileId")?;
            let mut next_boot = desktop.bootstrap.read().await.clone();
            if target_mode == RunMode::Remote {
                if let Some(pid) = profile_id {
                    if !next_boot.profiles.iter().any(|p| p.id == pid) {
                        return Err(AppError::validation("profileId", "指定的远程连接配置不存在"));
                    }
                    next_boot.active_profile_id = Some(pid);
                } else if next_boot.active_profile().is_none() {
                    return Err(AppError::validation("profileId", "请先添加并选择一个远程服务端配置"));
                }
            }
            next_boot.run_mode = Some(target_mode);
            // 先原子落盘（失败直接返回，不中断当前运行态），再优雅关闭当前模式并重启
            next_boot.save_atomic(&desktop.paths.bootstrap_file())?;
            *desktop.bootstrap.write().await = next_boot;
            desktop.shutdown().await;
            app.restart();
        }
        "remote_auth_status" => {
            let r = desktop
                .remote()
                .ok_or_else(|| AppError::conflict_t("notRemoteMode", "当前不是远程客户端模式"))?;
            return Ok(serde_json::to_value(r.client.auth_status().await?)?);
        }
        "remote_auth_setup" => {
            let r = desktop
                .remote()
                .ok_or_else(|| AppError::conflict_t("notRemoteMode", "当前不是远程客户端模式"))?;
            let password: String = arg(&args, "password")?;
            r.client.auth_setup(&password).await?;
            return Ok(Value::Null);
        }
        "remote_auth_login" => {
            let r = desktop
                .remote()
                .ok_or_else(|| AppError::conflict_t("notRemoteMode", "当前不是远程客户端模式"))?;
            let password: String = arg(&args, "password")?;
            r.client.auth_login(&password).await?;
            return Ok(Value::Null);
        }
        "remote_auth_logout" => {
            let r = desktop
                .remote()
                .ok_or_else(|| AppError::conflict_t("notRemoteMode", "当前不是远程客户端模式"))?;
            r.client.auth_logout().await?;
            return Ok(Value::Null);
        }
        "remote_auth_change_password" => {
            let r = desktop
                .remote()
                .ok_or_else(|| AppError::conflict_t("notRemoteMode", "当前不是远程客户端模式"))?;
            let current: String = arg(&args, "current")?;
            let password: String = arg(&args, "password")?;
            r.client.auth_change_password(&current, &password).await?;
            return Ok(Value::Null);
        }
        "remote_reconnect" => {
            let r = desktop
                .remote()
                .ok_or_else(|| AppError::conflict_t("notRemoteMode", "当前不是远程客户端模式"))?;
            let res = r.client.probe_active().await?;
            return Ok(serde_json::to_value(res)?);
        }
        "open_repo" => {
            app.opener()
                .open_url(REPO_URL, None::<&str>)
                .map_err(|e| AppError::Platform(format!("无法打开网页：{e}")))?;
            return Ok(Value::Null);
        }
        "open_bangumi" => {
            let id: i64 = arg(&args, "id")?;
            app.opener()
                .open_url(format!("https://bgm.tv/subject/{id}"), None::<&str>)
                .map_err(|e| AppError::Platform(format!("无法打开网页：{e}")))?;
            return Ok(Value::Null);
        }
        "open_mpv_download" => {
            app.opener()
                .open_url("https://mpv.io/installation/", None::<&str>)
                .map_err(|e| AppError::Platform(format!("无法打开网页：{e}")))?;
            return Ok(Value::Null);
        }
        "check_update" => return Ok(serde_json::to_value(updater::check(&app, desktop.local_host()).await?)?),
        "install_update" => {
            updater::install(&app, desktop.local_host()).await?;
            return Ok(Value::Null);
        }
        "quit_app" => {
            app.exit(0);
            return Ok(Value::Null);
        }
        "save_text_file" => {
            return Ok(serde_json::to_value(
                save_text_file(&app, arg(&args, "title")?, arg(&args, "fileName")?, arg(&args, "contents")?).await?,
            )?);
        }
        _ => {}
    }

    // 2. 按运行模式分发业务与系统命令
    match &desktop.runtime {
        RuntimeKind::Pending { .. } => {
            if cmd == "get_media_base" {
                return Ok(Value::Null);
            }
            Err(AppError::conflict_t("modeNotSelected", "请先选择运行模式"))
        }
        RuntimeKind::Local(host) => match cmd.as_str() {
            "open_location" => {
                let path = location_path(host, arg::<Location>(&args, "location")?).await;
                tokio::fs::create_dir_all(&path).await?;
                app.opener()
                    .open_path(path.to_string_lossy(), None::<&str>)
                    .map_err(|e| AppError::Platform(format!("无法打开目录：{e}")))?;
                Ok(Value::Null)
            }
            "pick_directory" => Ok(serde_json::to_value(pick_directory(&app, arg(&args, "title")?, arg(&args, "initial")?).await?)?),
            "save_export" => {
                let kind: String = arg(&args, "kind")?;
                let content = match kind.as_str() {
                    "data" => serde_json::to_string_pretty(&crate::commands::data::export_data(host).await?)?,
                    "diagnostics" => crate::commands::data::get_diagnostics(host).await?,
                    _ => return Err(AppError::NotFound),
                };
                let Some(path) = pick_save_path(&app, arg(&args, "title")?, arg(&args, "fileName")?).await? else {
                    return Ok(Value::Null);
                };
                tokio::fs::write(&path, content).await?;
                Ok(serde_json::to_value(path)?)
            }
            "open_import" => {
                let Some(path) = pick_open_path(&app, arg(&args, "title")?).await? else {
                    return Ok(Value::Null);
                };
                let raw = tokio::fs::read(&path).await?;
                let data: Value =
                    serde_json::from_slice(&raw).map_err(|e| AppError::validation_t("data", "importInvalid", &[], format!("不是 AniNest 导出的文件：{e}")))?;
                Ok(serde_json::to_value(crate::commands::data::import_data(host, data).await?)?)
            }
            "update_settings" => {
                let res = crate::commands::dispatch(host, &cmd, args).await?;
                // 同步本地模式的通用偏好到 app-mode.json，确保切换模式后主题/语言/托盘保持一致
                let g = host.settings.read().await.general.clone();
                let mut boot = desktop.bootstrap.write().await;
                boot.prefs = ClientPrefs {
                    language: g.language,
                    theme: g.theme,
                    launch_at_login: g.launch_at_login,
                    minimize_to_tray: g.minimize_to_tray,
                };
                desktop.minimize_to_tray.store(g.minimize_to_tray, Ordering::Relaxed);
                let _ = boot.save_atomic(&desktop.paths.bootstrap_file());
                Ok(res)
            }
            _ => crate::commands::dispatch(host, &cmd, args).await,
        },
        RuntimeKind::Remote(r) => match cmd.as_str() {
            // 桌面远程模式的 `get_app_info` 返回桌面客户端自身版本与客户端独立目录，仅 `onboarding` 取自服务端业务态
            "get_app_info" => {
                let onboarding = r
                    .client
                    .invoke("get_app_info", json!({}))
                    .await
                    .ok()
                    .and_then(|v| v.get("onboarding").and_then(Value::as_bool))
                    .unwrap_or(false);
                Ok(json!({
                    "name": "AniNest",
                    "version": env!("CARGO_PKG_VERSION"),
                    "platform": std::env::consts::OS,
                    "mode": "desktop",
                    "dataDir": r.paths.root,
                    "logDir": r.paths.logs,
                    "onboarding": onboarding,
                }))
            }
            // 桌面客户端升级后的「更新内容」按桌面端自身版本拉取，避免被旧版服务端截断
            "get_release_notes" => {
                let since: Option<String> = opt_arg(&args, "since")?;
                let notes = crate::providers::github_release::since_direct(r.client.api_http(), since.as_deref(), env!("CARGO_PKG_VERSION")).await?;
                Ok(serde_json::to_value(notes)?)
            }
            // 远程 Docker 服务端的独立更新接口（与桌面客户端自身的 check_update / install_update 分离）
            "remote_check_server_update" => r.client.invoke("check_update", json!({})).await,
            "remote_install_server_update" => r.client.invoke("install_update", json!({})).await,
            "remote_server_install_status" => r.client.invoke("install_status", json!({})).await,
            "get_media_base" => Ok(serde_json::to_value(&r.media_base)?),
            "pick_directory" => Err(AppError::validation_t(
                "path",
                "remoteLocalPickerForbidden",
                &[],
                "远程模式下不能选择本机目录，请在服务端目录选择器中操作",
            )),
            "open_location" => match arg::<Location>(&args, "location")? {
                Location::Logs => {
                    tokio::fs::create_dir_all(&r.paths.logs).await?;
                    app.opener()
                        .open_path(r.paths.logs.to_string_lossy(), None::<&str>)
                        .map_err(|e| AppError::Platform(format!("无法打开目录：{e}")))?;
                    Ok(Value::Null)
                }
                _ => Err(AppError::validation_t(
                    "location",
                    "remoteLocalLocationForbidden",
                    &[],
                    "远程模式下业务文件位于 Docker 服务端，不能打开本机目录",
                )),
            },
            // 远程模式不运行本地 mpv / 插帧组件
            "get_player_state" => Ok(json!({ "available": false, "playingMediaId": null })),
            "get_enhance_status" => Ok(json!({ "state": "unsupported" })),
            "play_media" | "stop_player" | "install_enhance_runtime" | "remove_enhance_runtime" => Err(AppError::conflict_t(
                "remoteLocalPlayerUnsupported",
                "远程客户端模式使用应用内播放页或外部播放器链接，不启动本机播放器组件",
            )),
            "save_export" => {
                let kind: String = arg(&args, "kind")?;
                let content = match kind.as_str() {
                    "data" => serde_json::to_string_pretty(&r.client.invoke("export_data", json!({})).await?)?,
                    "diagnostics" => {
                        let v = r.client.invoke("get_diagnostics", json!({})).await?;
                        v.as_str().unwrap_or_default().to_owned()
                    }
                    _ => return Err(AppError::NotFound),
                };
                let Some(path) = pick_save_path(&app, arg(&args, "title")?, arg(&args, "fileName")?).await? else {
                    return Ok(Value::Null);
                };
                tokio::fs::write(&path, content).await?;
                Ok(serde_json::to_value(path)?)
            }
            "open_import" => {
                let Some(path) = pick_open_path(&app, arg(&args, "title")?).await? else {
                    return Ok(Value::Null);
                };
                let raw = tokio::fs::read(&path).await?;
                let data: Value =
                    serde_json::from_slice(&raw).map_err(|e| AppError::validation_t("data", "importInvalid", &[], format!("不是 AniNest 导出的文件：{e}")))?;
                r.client.invoke("import_data", json!({ "data": data })).await
            }
            // 业务命令统一转发至 Docker 服务端
            _ => r.client.invoke(&cmd, args).await,
        },
    }
}

pub fn run() {
    let app = tauri::Builder::default()
        // 单实例必须最先注册：重复启动时唤起已有窗口。
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| window::show_main(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![autostart::MINIMIZED_ARG]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .manage(updater::PendingUpdate::default())
        .setup(|app| {
            let paths = match AppPaths::resolve() {
                Ok(p) => p,
                Err(e) => {
                    super::fatal::show_fatal(&e.to_string());
                    std::process::exit(1);
                }
            };
            let mut bootstrap = match BootstrapConfig::load_or_detect(&paths) {
                Ok(b) => b,
                Err(e) => {
                    super::fatal::show_fatal(&e.to_string());
                    std::process::exit(1);
                }
            };

            let (runtime, language, minimize_to_tray) = match bootstrap.run_mode {
                Some(RunMode::Local) => {
                    let state = match tauri::async_runtime::block_on(crate::init_state()) {
                        Ok(s) => s,
                        Err(e) => {
                            tracing::error!(error = %e, "本地模式启动失败");
                            super::fatal::show_fatal(&e.to_string());
                            std::process::exit(1);
                        }
                    };
                    sync_autostart_local(app.handle(), &state);
                    let general = state.settings.blocking_read().general.clone();
                    bootstrap.prefs = ClientPrefs {
                        language: general.language,
                        theme: general.theme,
                        launch_at_login: general.launch_at_login,
                        minimize_to_tray: general.minimize_to_tray,
                    };
                    let _ = bootstrap.save_atomic(&paths.bootstrap_file());
                    let host = Host::new(state, Box::new(Desktop(app.handle().clone())), app.path().resource_dir().ok());
                    crate::start_background(&host);
                    if let Err(e) = crate::media_http::spawn_local(&host) {
                        tracing::error!(error = %e, "本机媒体服务启动失败");
                    }
                    (RuntimeKind::Local(host), general.language, general.minimize_to_tray)
                }
                Some(RunMode::Remote) => {
                    let remote_paths = paths.remote_paths();
                    if let Err(e) = remote_paths.ensure() {
                        super::fatal::show_fatal(&format!("无法初始化远程模式目录：{e}"));
                        std::process::exit(1);
                    }
                    let log = logging::init(&remote_paths.logs, LogLevel::Info).ok();
                    tracing::info!(
                        version = env!("CARGO_PKG_VERSION"),
                        remote_dir = %remote_paths.root.display(),
                        "AniNest 桌面端以远程客户端模式启动（不启动本地业务后端）"
                    );
                    if let Some(actual) = autostart::is_enabled(app.handle()) {
                        bootstrap.prefs.launch_at_login = actual;
                    }
                    let emit_handle = app.handle().clone();
                    let client = match RemoteClient::new(bootstrap.active_profile().cloned(), move |ev| {
                        let _ = emit_handle.emit(ev, ());
                    }) {
                        Ok(c) => Arc::new(c),
                        Err(e) => {
                            super::fatal::show_fatal(&e.to_string());
                            std::process::exit(1);
                        }
                    };
                    let cancel = CancellationToken::new();
                    let media_base = match remote::media_proxy::spawn_media_proxy(client.clone(), cancel.clone()) {
                        Ok(base) => base,
                        Err(e) => {
                            tracing::error!(error = %e, "远程模式本机媒体代理启动失败");
                            String::new()
                        }
                    };
                    remote::sse::spawn_sse(client.clone(), cancel.clone());
                    // 后台探测初始连接与认证状态
                    let probe_client = client.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = probe_client.probe_active().await;
                    });
                    let lang = bootstrap.prefs.language;
                    let tray_min = bootstrap.prefs.minimize_to_tray;
                    (
                        RuntimeKind::Remote(RemoteRuntime {
                            client,
                            media_base,
                            cancel,
                            paths: remote_paths,
                            _log: log,
                        }),
                        lang,
                        tray_min,
                    )
                }
                None => {
                    let remote_paths = paths.remote_paths();
                    let _ = remote_paths.ensure();
                    let log = logging::init(&remote_paths.logs, LogLevel::Info).ok();
                    tracing::info!(version = env!("CARGO_PKG_VERSION"), "AniNest 首次启动：等待用户选择运行模式");
                    let lang = bootstrap.prefs.language;
                    let tray_min = bootstrap.prefs.minimize_to_tray;
                    (RuntimeKind::Pending { _log: log }, lang, tray_min)
                }
            };

            app.manage(DesktopState {
                paths,
                bootstrap: RwLock::new(bootstrap),
                minimize_to_tray: AtomicBool::new(minimize_to_tray),
                runtime,
            });
            tray::install(app.handle(), language)?;
            #[cfg(windows)]
            if let Some(hwnd) = window::main_window(app.handle()).and_then(|w| w.hwnd().ok()) {
                super::icon::apply_to_window(hwnd.0);
            }
            if !autostart::launched_minimized() {
                window::show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|w, event| {
            // 拖到缩放比例不同的显示器、或修改系统缩放后，换成对应尺寸的图标
            #[cfg(windows)]
            if let WindowEvent::ScaleFactorChanged { .. } = event {
                if let Ok(hwnd) = w.hwnd() {
                    super::icon::apply_to_window(hwnd.0);
                }
                super::icon::apply_to_tray(w.app_handle());
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                if w.label() != window::MAIN {
                    return;
                }
                let to_tray = w
                    .app_handle()
                    .try_state::<DesktopState>()
                    .map(|s| s.minimize_to_tray.load(Ordering::Relaxed))
                    .unwrap_or(false);
                if to_tray {
                    api.prevent_close();
                    let _ = w.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![api])
        .build(tauri::generate_context!());

    let app = match app {
        Ok(app) => app,
        Err(err) => {
            super::fatal::show_fatal(&err.to_string());
            std::process::exit(1);
        }
    };

    app.run(|handle, event| match event {
        RunEvent::Exit => {
            if let Some(desktop) = handle.try_state::<DesktopState>() {
                tauri::async_runtime::block_on(desktop.shutdown());
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => window::show_main(handle),
        _ => {}
    });
}
