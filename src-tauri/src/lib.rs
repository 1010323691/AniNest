//! AniNest：桌面版（Windows / macOS）与服务端版（NAS / Docker 网页访问）共用的应用核心。

#[cfg(feature = "media")]
mod audio_transcode;
mod commands;
mod config;
mod core;
mod database;
mod downloader;
#[cfg(feature = "media")]
mod fmp4;
#[cfg(feature = "media")]
mod hls;
mod library;
#[cfg(feature = "media")]
mod media_http;
#[cfg(feature = "media")]
mod mkv;
mod models;
pub(crate) mod notify;
#[cfg(feature = "desktop")]
mod platform;
mod player;
mod providers;
#[cfg(test)]
mod rehearsal;
mod scheduler;
#[cfg(feature = "server")]
pub mod server;
#[cfg(feature = "server")]
mod server_update;
mod subscription;
#[cfg(feature = "server")]
mod web_auth;
#[cfg(feature = "media")]
mod web_subtitles;

use std::sync::Arc;

use tokio::sync::{Mutex, Notify, RwLock};

use crate::core::host::Host;
use crate::core::paths::AppPaths;
use crate::core::state::AppState;
use crate::core::{AppResult, logging};

#[cfg(feature = "desktop")]
pub use platform::desktop::run;

pub(crate) async fn init_state() -> AppResult<AppState> {
    let paths = AppPaths::resolve()?;
    paths.ensure()?;
    // 先初始化日志，确保数据库等后续步骤失败时也有记录
    let log = logging::init(&paths.logs, config::LogLevel::Info)?;
    tracing::info!(version = env!("CARGO_PKG_VERSION"), data_dir = %paths.root.display(), "AniNest 启动");
    let db = database::connect_with_backup(&paths.database_file(), &paths.backups).await?;
    let subscriptions = subscription::service::SubscriptionService { db: &db };
    for (id,) in sqlx::query_as::<_, (i64,)>("SELECT DISTINCT subscription_id FROM release WHERE parser_version < ?")
        .bind(providers::release_parser::PARSER_VERSION)
        .fetch_all(&db)
        .await?
    {
        subscriptions.reparse(&subscriptions.get(id).await?).await?;
    }
    let first_run = commands::data::detect_first_run(&db).await?;
    let mut settings = config::load_settings(&db).await?;
    // 旧版本开的详细日志没有记录开始时间：从本次启动算起；已超过 24 小时的直接回到 info
    let now = core::maintenance::now_secs();
    let mut verbose = settings.clone();
    if core::maintenance::track_verbose(&settings, &mut verbose, now) {
        settings = verbose;
        config::save_settings(&db, &settings).await?;
    }
    if let Some(reverted) = core::maintenance::expire_verbose(&settings, now) {
        settings = reverted;
        config::save_settings(&db, &settings).await?;
    }
    log.set_level(settings.diagnostics.log_level)?;
    let http = Arc::new(providers::http::Http::new(&settings.network, db.clone())?);
    http.prune_cache().await;
    let engine = downloader::create_engine(&paths, &settings);
    let bangumi = providers::bangumi::Bangumi::new(http.clone());
    // 补充数据先从缓存载入，联网更新交给后台预加载
    bangumi.data.load_cached(&subscriptions.air_months().await?).await;
    Ok(AppState {
        paths,
        bangumi,
        custom_rss: providers::source::CustomRss::new(http.clone()),
        sites: providers::sites::SiteSearch::new(http.clone()),
        http,
        db,
        minimize_to_tray: std::sync::atomic::AtomicBool::new(settings.general.minimize_to_tray),
        onboarding: std::sync::atomic::AtomicBool::new(first_run),
        ui_active_at: std::sync::atomic::AtomicI64::new(chrono::Utc::now().timestamp()),
        settings: RwLock::new(settings),
        log,
        refresh_lock: Mutex::new(()),
        download_cleanup_lock: Mutex::new(()),
        engine,
        download_notify: Notify::new(),
        player: player::session::Player::default(),
    })
}

/// 启动订阅调度与下载循环（应用退出时由 [`Host::shutdown`] 取消）
pub(crate) fn start_background(host: &Host) {
    notify::spawn(host.clone());
    scheduler::spawn(host.clone());
    scheduler::spawn_list_warmer(host.clone());
    downloader::runner::spawn(host.clone());
    core::maintenance::spawn(host.clone());
}
