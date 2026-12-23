//! AniNest：桌面版（Windows / macOS）与服务端版（NAS / Docker 网页访问）共用的应用核心。

#[cfg(feature = "media")]
mod audio_transcode;
mod cloud;
mod commands;
mod config;
mod core;
mod danmaku;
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
mod online;
#[cfg(all(feature = "desktop", not(target_os = "android")))]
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

#[cfg(all(feature = "desktop", not(target_os = "android")))]
pub use platform::desktop::run;

pub(crate) async fn init_state() -> AppResult<AppState> {
    let paths = AppPaths::resolve()?;
    paths.ensure()?;
    // 先初始化日志，确保数据库等后续步骤失败时也有记录
    let log = logging::init(&paths.logs, config::LogLevel::Info)?;
    tracing::info!(version = env!("CARGO_PKG_VERSION"), data_dir = %paths.root.display(), "AniNest 启动");
    let db = database::connect_with_backup(&paths.database_file(), &paths.backups).await?;
    let subscriptions = subscription::service::SubscriptionService::new(&db);
    let first_run = commands::data::detect_first_run(&db).await?;
    let mut settings = config::load_settings(&db).await?;
    #[cfg(target_os = "android")]
    {
        settings.general.watch_mode = config::WatchMode::Online;
    }
    if !settings.storage.dirs_confirmed && !first_run && legacy_default_dirs(&db).await? {
        // 旧版本从没保存过设置、一直用默认目录的安装：默认目录就是实际在用的目录
        settings.storage.dirs_confirmed = true;
        config::save_settings(&db, &settings).await?;
    }
    let gate = {
        let s = settings.clone();
        tokio::task::spawn_blocking(move || core::policy::Gate::new(&s))
            .await
            .map_err(|e| core::AppError::Platform(format!("检查保存位置失败：{e}")))?
    };
    // 解析器升级后重新解析旧资源：会撤回集号变化的已选资源，在线模式或目录未就绪时推迟到切回资源库模式再做
    if gate.open() {
        reparse_outdated(&db).await?;
    }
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
    danmaku::store::prune(&db).await;
    let engine = downloader::create_engine(&paths, &settings, gate.open());
    let bangumi = providers::bangumi::Bangumi::new(http.clone());
    // 补充数据先从缓存载入，联网更新交给后台预加载
    bangumi.data.load_cached(&subscriptions.air_months().await?).await;
    let online_cache = paths.cache.join("online-stream");
    online::stream::purge_abandoned(online_cache.clone()).await;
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
        library_probes: Default::default(),
        download_notify: Notify::new(),
        player: player::session::Player::default(),
        online: Arc::new(online::stream::Manager::new(online_cache)),
        gate,
    })
}

/// 用旧解析器入库的资源按当前解析器重新解析
pub(crate) async fn reparse_outdated(db: &sqlx::SqlitePool) -> AppResult<()> {
    let subscriptions = subscription::service::SubscriptionService::new(db);
    for (id,) in sqlx::query_as::<_, (i64,)>("SELECT DISTINCT subscription_id FROM release WHERE parser_version < ?")
        .bind(providers::release_parser::PARSER_VERSION)
        .fetch_all(db)
        .await?
    {
        subscriptions.reparse(&subscriptions.get(id).await?).await?;
    }
    Ok(())
}

/// 没有保存过设置，但已有下载任务或媒体库记录：说明在用默认目录
async fn legacy_default_dirs(db: &sqlx::SqlitePool) -> AppResult<bool> {
    let (saved, used): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM app_settings WHERE key = 'settings'),
                (SELECT COUNT(*) FROM download_task) + (SELECT COUNT(*) FROM media_file)",
    )
    .fetch_one(db)
    .await?;
    Ok(saved == 0 && used > 0)
}

/// 启动订阅调度与下载循环（应用退出时由 [`Host::shutdown`] 取消）
pub(crate) fn start_background(host: &Host) {
    notify::spawn(host.clone());
    scheduler::spawn(host.clone());
    scheduler::spawn_list_warmer(host.clone());
    downloader::runner::spawn(host.clone());
    subscription::speed::spawn(host.clone());
    core::maintenance::spawn(host.clone());
    cloud::spawn_heartbeat(host.clone());
    cloud::sync::spawn(host.clone());
}

#[cfg(any(target_os = "android", test))]
mod activity;
#[cfg(target_os = "android")]
mod android;
