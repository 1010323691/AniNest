//! Android runs a single online-only Host. No remote profiles or server API.
use crate::core::{
    AppError, AppResult,
    host::{Host, Platform},
    paths::AppPaths,
};
use jni::{EnvUnowned, jni_mangle, objects::JObject};
use serde_json::{Value, json};
use std::sync::{
    LazyLock, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use tauri::{AppHandle, Emitter, Manager};

pub static PATHS: OnceLock<AppPaths> = OnceLock::new();
static HOST: OnceLock<Host> = OnceLock::new();
static FOREGROUND: AtomicBool = AtomicBool::new(false);
static ACTIVE: LazyLock<tokio::sync::watch::Sender<bool>> = LazyLock::new(|| tokio::sync::watch::channel(false).0);

#[jni_mangle("com.aninest.android.MainActivity")]
pub fn setActive<'a>(_: EnvUnowned<'a>, _: JObject<'a>, foreground: bool, active: bool) {
    FOREGROUND.store(foreground, Ordering::Release);
    if *ACTIVE.borrow() == active {
        return;
    }
    ACTIVE.send_replace(active);
    if !active && let Some(host) = HOST.get() {
        let host = host.clone();
        Host::spawn(async move {
            host.online.suspend().await;
        });
    }
}

pub fn foreground() -> bool {
    FOREGROUND.load(Ordering::Acquire)
}
pub fn check_active() -> AppResult<()> {
    if *ACTIVE.borrow() { Ok(()) } else { Err(AppError::Cancelled) }
}

static QUOTA: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(4);
pub fn quota_gib() -> u64 {
    QUOTA.load(Ordering::Relaxed)
}
fn valid_size(gib: u64) -> bool {
    matches!(gib, 2 | 4 | 8 | 16 | 32)
}

struct Android(AppHandle);
impl Platform for Android {
    fn emit(&self, event: &'static str) {
        let _ = self.0.emit(event, ());
    }
}

#[tauri::command]
async fn api(app: AppHandle, host: tauri::State<'_, Host>, cmd: String, args: Value) -> AppResult<Value> {
    match cmd.as_str() {
        "android_update" => {
            return Ok(json!(crate::providers::github_release::android_version(&host.http).await?));
        }
        "open_bangumi" | "open_repo" | "open_android_release" => {
            let link = match cmd.as_str() {
                "open_bangumi" => format!("https://bgm.tv/subject/{}", args["id"].as_i64().filter(|n| *n > 0).ok_or(AppError::NotFound)?),
                "open_repo" => "https://github.com/1010323691/AniNest".to_owned(),
                _ => {
                    let tag = args["tag"]
                        .as_str()
                        .filter(|s| s.bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b'v'))
                        .ok_or(AppError::NotFound)?;
                    format!(
                        "https://github.com/1010323691/AniNest/releases/download/{tag}/AniNest-{}-android-arm64.apk",
                        tag.trim_start_matches('v')
                    )
                }
            };
            return app
                .state::<tauri::plugin::PluginHandle<tauri::Wry>>()
                .run_mobile_plugin_async("openLink", json!({"url":link}))
                .await
                .map_err(|e| AppError::Platform(e.to_string()));
        }
        "android_cache" => {
            if let Some(size) = args["size"].as_u64() {
                if !valid_size(size) {
                    return Err(AppError::Cancelled);
                }
                tokio::fs::write(host.paths.config.join("online-quota"), size.to_string()).await?;
                QUOTA.store(size, Ordering::Relaxed);
            }
            if args["clear"] == true {
                host.online.clear_idle_cache().await?;
            }
            return Ok(json!(quota_gib()));
        }
        "android_media" => {
            if args["action"] == "open" {
                check_active()?;
                let base = crate::media_http::local_base().ok_or(AppError::NotFound)?;
                if !args["url"].as_str().is_some_and(|u| u.starts_with(&format!("{base}/api/stream/"))) {
                    return Err(AppError::NotFound);
                }
            }
            return app
                .state::<tauri::plugin::PluginHandle<tauri::Wry>>()
                .run_mobile_plugin_async("control", args)
                .await
                .map_err(|e| AppError::Platform(e.to_string()));
        }
        "get_runtime_context" => {
            return Ok(
                json!({"mode":"local","isDesktopShell":false,"platform":"android","activeProfile":null,"connectionState":null,"serverVersion":null,"prefs":null}),
            );
        }
        "create_stream" | "start_source_probe" => {
            // Subscription precedes the check. Even a quick stop/start invalidates this request.
            let mut active = ACTIVE.subscribe();
            check_active()?;
            return tokio::select! {
                biased;
                _ = active.changed() => Err(AppError::Cancelled),
                result = crate::commands::dispatch(&host, &cmd, args) => result,
            };
        }
        "update_settings" => {
            if args.pointer("/patch/storage").is_some() || args.pointer("/patch/general/watchMode").is_some_and(|v| v != "online") {
                return Err(AppError::Cancelled);
            }
        }
        "get_app_info"
        | "get_release_notes"
        | "get_settings"
        | "get_watch_status"
        | "complete_onboarding"
        | "test_network"
        | "reset_settings"
        | "detect_site"
        | "get_calendar"
        | "get_season"
        | "get_list_progress"
        | "get_source_status"
        | "probe_source"
        | "search_anime"
        | "get_anime"
        | "list_subscriptions"
        | "subscribe"
        | "unsubscribe"
        | "prepare_subscribe"
        | "draft_status"
        | "confirm_subscribe"
        | "cancel_subscribe"
        | "switch_group"
        | "update_subscription"
        | "list_release_groups"
        | "list_releases"
        | "refresh_subscription"
        | "refresh_all_subscriptions"
        | "list_library"
        | "list_library_files"
        | "get_play_catalog"
        | "local_episode_available"
        | "get_episode_target"
        | "save_episode_progress"
        | "set_episode_watched"
        | "get_source_probe"
        | "cancel_source_probe"
        | "report_stream_quality"
        | "stream_heartbeat"
        | "confirm_stream_file"
        | "release_stream"
        | "get_media_base" => (),
        _ => return Err(AppError::NotFound),
    }
    crate::commands::dispatch(&host, &cmd, args).await
}

#[tauri::mobile_entry_point]
pub fn run() {
    tauri::Builder::default()
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("playback")
                .setup(|app, api| {
                    app.manage(api.register_android_plugin("com.aninest.android", "PlaybackPlugin")?);
                    Ok(())
                })
                .build(),
        )
        .setup(|app| {
            let mut paths = AppPaths::from_root(app.path().app_data_dir()?);
            paths.cache = app.path().app_cache_dir()?;
            if let Some(gib) = std::fs::read_to_string(paths.config.join("online-quota"))
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|v| valid_size(*v))
            {
                QUOTA.store(gib, Ordering::Relaxed);
            }
            PATHS.set(paths).map_err(|_| "duplicate Android runtime")?;
            let state = tauri::async_runtime::block_on(crate::init_state())?;
            let host = Host::new(state, Box::new(Android(app.handle().clone())), None);
            crate::media_http::spawn_local(&host)?;
            let _ = HOST.set(host.clone());
            crate::scheduler::spawn(host.clone());
            app.manage(host);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![api])
        .run(tauri::generate_context!())
        .expect("Android startup");
}
