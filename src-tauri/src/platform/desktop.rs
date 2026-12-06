//! 桌面版入口：Tauri 窗口 + 托盘。界面命令统一经 [`api`] 进入 [`crate::commands::dispatch`]，
//! 只有打开目录、打开项目主页、系统对话框、自动更新、退出这类需要窗口的操作在这里处理。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use super::{autostart, tray, updater, window};
use crate::commands::app::{Location, location_path};
use crate::core::host::{Host, Platform};
use crate::core::state::AppState;
use crate::core::{AppError, AppResult};

/// 项目主页（「更新内容」弹窗里的求 Star 按钮）
const REPO_URL: &str = "https://github.com/1010323691/AniNest";

/// 关闭播放器（保存断点）、下载内核与数据库，只做一次：
/// 安装更新前会提前关闭，之后若重启回旧版本，退出事件不再重复关闭。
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

/// 以系统实际的开机启动状态为准（用户可能在系统设置中修改过）。
fn sync_autostart(app: &AppHandle, state: &AppState) {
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

#[tauri::command]
async fn api(app: AppHandle, host: tauri::State<'_, Host>, cmd: String, args: Value) -> AppResult<Value> {
    match cmd.as_str() {
        "open_location" => {
            let path = location_path(&host, arg::<Location>(&args, "location")?).await;
            tokio::fs::create_dir_all(&path).await?;
            app.opener()
                .open_path(path.to_string_lossy(), None::<&str>)
                .map_err(|e| AppError::Platform(format!("无法打开目录：{e}")))?;
            Ok(Value::Null)
        }
        // 只打开固定的项目主页，前端不能传入任意网址
        "open_repo" => {
            app.opener()
                .open_url(REPO_URL, None::<&str>)
                .map_err(|e| AppError::Platform(format!("无法打开网页：{e}")))?;
            Ok(Value::Null)
        }
        // 番剧的 Bangumi 条目页：只接收条目 id，网址由后端拼出
        "open_bangumi" => {
            let id: i64 = arg(&args, "id")?;
            app.opener()
                .open_url(format!("https://bgm.tv/subject/{id}"), None::<&str>)
                .map_err(|e| AppError::Platform(format!("无法打开网页：{e}")))?;
            Ok(Value::Null)
        }
        // macOS 没有随应用分发 mpv：播放器不可用时打开 mpv 官网的安装页
        "open_mpv_download" => {
            app.opener()
                .open_url("https://mpv.io/installation/", None::<&str>)
                .map_err(|e| AppError::Platform(format!("无法打开网页：{e}")))?;
            Ok(Value::Null)
        }
        "pick_directory" => Ok(serde_json::to_value(pick_directory(&app, arg(&args, "title")?, arg(&args, "initial")?).await?)?),
        "save_text_file" => Ok(serde_json::to_value(
            save_text_file(&app, arg(&args, "title")?, arg(&args, "fileName")?, arg(&args, "contents")?).await?,
        )?),
        // 导出数据 / 诊断信息：内容只在后端生成，前端只能选「哪一种」，不能写入任意内容；返回保存的路径，取消时为 null
        "save_export" => {
            let kind: String = arg(&args, "kind")?;
            let content = match kind.as_str() {
                "data" => serde_json::to_string_pretty(&crate::commands::data::export_data(&host).await?)?,
                "diagnostics" => crate::commands::data::get_diagnostics(&host).await?,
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
            Ok(serde_json::to_value(crate::commands::data::import_data(&host, data).await?)?)
        }
        "check_update" => Ok(serde_json::to_value(updater::check(&app, &host).await?)?),
        "install_update" => {
            updater::install(&app, &host).await?;
            Ok(Value::Null)
        }
        "quit_app" => {
            app.exit(0);
            Ok(Value::Null)
        }
        _ => crate::commands::dispatch(&host, &cmd, args).await,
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
            let state = match tauri::async_runtime::block_on(crate::init_state()) {
                Ok(s) => s,
                Err(e) => {
                    tracing::error!(error = %e, "启动失败");
                    super::fatal::show_fatal(&e.to_string());
                    std::process::exit(1);
                }
            };
            sync_autostart(app.handle(), &state);
            let language = state.settings.blocking_read().general.language;
            let host = Host::new(state, Box::new(Desktop(app.handle().clone())), app.path().resource_dir().ok());
            crate::start_background(&host);
            // 播放页读取媒体文件与字幕：失败时播放页不可用，桌面版仍可用 mpv 播放
            if let Err(e) = crate::media_http::spawn_local(&host) {
                tracing::error!(error = %e, "本机媒体服务启动失败");
            }
            app.manage(host);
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
                    .try_state::<Host>()
                    .map(|s| s.minimize_to_tray.load(std::sync::atomic::Ordering::Relaxed))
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
        // 关闭播放器（保存断点）、下载内核与数据库
        RunEvent::Exit => {
            if let Some(host) = handle.try_state::<Host>() {
                tauri::async_runtime::block_on(shutdown_once(&host));
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => window::show_main(handle),
        _ => {}
    });
}
