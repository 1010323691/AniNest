use crate::commands::downloads::remove_task;
use crate::core::AppResult;
use crate::core::host::Host;
use crate::downloader::runner::{EVENT_DOWNLOADS_CHANGED, EVENT_LIBRARY_CHANGED};
use crate::library::service::Library;
use crate::scheduler::{self, EVENT_SUBSCRIPTIONS_CHANGED};
use crate::subscription::groups::GroupSummary;
use crate::subscription::service::{RefreshOutcome, ReleaseView, SubscriptionPatch, SubscriptionService, SubscriptionView};

pub async fn list_subscriptions(state: &Host) -> AppResult<Vec<SubscriptionView>> {
    let mut list = SubscriptionService { db: &state.db }.list().await?;
    // 补上放送信息：卡片的已播集数与「已完结」筛选按精确时刻判断
    for view in &mut list {
        state.bangumi.data.annotate(std::slice::from_mut(&mut view.anime));
    }
    Ok(list)
}

/// 一键追番：建立订阅后在后台立即刷新一次资源。
pub async fn subscribe(state: &Host, anime_id: i64) -> AppResult<SubscriptionView> {
    let view = SubscriptionService { db: &state.db }.subscribe(&state.bangumi, anime_id).await?;
    let id = view.subscription.id;
    let host = state.clone();
    Host::spawn(async move {
        if let Err(e) = scheduler::refresh_one(&host, id).await {
            tracing::warn!(id, error = %e, "首次刷新失败");
        }
    });
    Ok(view)
}

/// 取消追番：移除这部番的下载任务并删除已下载的文件，媒体库里的番剧目录直接删除，最后删除订阅。
/// 任一下载任务删不掉（例如下载内核未运行）时整体中止，订阅保留，可以稍后重试。
pub async fn unsubscribe(state: &Host, id: i64) -> AppResult<()> {
    // 先等正在进行的入库结束，避免等大文件复制时占用刷新锁
    let _downloads_guard = state.download_cleanup_lock.lock().await;
    // 持刷新锁：清理期间不会有刷新为这部番再选出新资源
    let _guard = state.refresh_lock.lock().await;
    let svc = SubscriptionService { db: &state.db };
    let anime_id = svc.get(id).await?.anime_id;
    let tasks: Vec<(i64, bool)> =
        sqlx::query_as("SELECT id, attempts > 0 AND info_hash IS NOT NULL FROM download_task WHERE subscription_id = ? OR anime_id = ?")
            .bind(id)
            .bind(anime_id)
            .fetch_all(&state.db)
            .await?;
    // 先整体检查：已交给下载内核的任务要靠内核删除文件，内核没在运行时什么都不动，避免删到一半
    if tasks.iter().any(|(_, in_engine)| *in_engine) && !matches!(state.engine.status().await, crate::downloader::engine::EngineStatus::Running { .. }) {
        return Err(crate::core::AppError::Conflict(
            "下载内核未运行，暂时无法删除这部番已下载的文件，请稍后再取消追番".into(),
        ));
    }
    for (task, _) in tasks {
        remove_task(state, task, true).await?;
    }
    let library_dir = state.settings.read().await.storage.library_dir.clone();
    let removed = Library { db: &state.db }.delete_anime(anime_id, &library_dir).await?;
    svc.unsubscribe(id).await?;
    tracing::info!(id, anime_id, removed, "已取消追番并清理文件");
    state.emit(EVENT_SUBSCRIPTIONS_CHANGED);
    state.emit(EVENT_DOWNLOADS_CHANGED);
    state.emit(EVENT_LIBRARY_CHANGED);
    Ok(())
}

/// 修改订阅设置；改了选源偏好时，尚未开始下载的集按新偏好重新选择。
pub async fn update_subscription(state: &Host, id: i64, patch: SubscriptionPatch) -> AppResult<SubscriptionView> {
    let reselect = patch.affects_selection();
    let svc = SubscriptionService { db: &state.db };
    // 改集数偏移会在媒体库里挪文件：与下载整理、取消追番互斥。加锁顺序与取消追番一致（先清理锁再刷新锁）
    let _downloads_guard = match patch.episode_offset {
        Some(_) => Some(state.download_cleanup_lock.lock().await),
        None => None,
    };
    let _guard = state.refresh_lock.lock().await;
    let (mut view, delta) = svc.update_with_delta(id, patch).await?;
    if delta != 0 {
        let library_dir = state.settings.read().await.storage.library_dir.clone();
        if svc.relabel_library(id, delta, &library_dir).await? {
            state.emit(EVENT_LIBRARY_CHANGED);
        }
    }
    if reselect {
        let settings = state.settings.read().await.clone();
        if svc.reevaluate(id, &settings).await? > 0 {
            state.download_notify.notify_one();
        }
        view = svc.find_by_anime(view.subscription.anime_id).await?.unwrap_or(view);
        state.emit(EVENT_DOWNLOADS_CHANGED);
    }
    Ok(view)
}

/// 手动「改用此版本」：同集其他版本未完成的下载会被移除；已完成的文件在新版本整理时替换（旧文件进回收站）。
pub async fn choose_release(state: &Host, release_id: i64, episode: Option<i64>) -> AppResult<()> {
    let tasks = SubscriptionService { db: &state.db }.choose_release(release_id, episode).await?;
    // 选源已生效；旧任务移除失败（如内核暂不可用）由下载循环持续重试，不把整个操作报成失败
    let _downloads_guard = state.download_cleanup_lock.lock().await;
    for id in tasks {
        if let Err(e) = remove_task(state, id, true).await {
            tracing::warn!(id, error = %e, "移除被替换版本的任务失败，稍后重试");
        }
    }
    state.download_notify.notify_one();
    state.emit(EVENT_SUBSCRIPTIONS_CHANGED);
    state.emit(EVENT_DOWNLOADS_CHANGED);
    Ok(())
}

pub async fn list_release_groups(state: &Host, subscription_id: i64) -> AppResult<Vec<GroupSummary>> {
    SubscriptionService { db: &state.db }.groups(subscription_id).await
}

pub async fn list_releases(state: &Host, subscription_id: i64) -> AppResult<Vec<ReleaseView>> {
    SubscriptionService { db: &state.db }.releases(subscription_id).await
}

pub async fn refresh_subscription(state: &Host, id: i64) -> AppResult<RefreshOutcome> {
    scheduler::refresh_one(state, id).await
}

pub async fn refresh_all_subscriptions(state: &Host) -> AppResult<()> {
    state.trigger_refresh();
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::sync::{Mutex, Notify, RwLock};

    use super::*;
    use crate::core::host::Platform;
    use crate::core::state::AppState;

    struct Silent;
    impl Platform for Silent {
        fn emit(&self, _: &'static str) {}
    }

    async fn host(dir: &std::path::Path) -> Host {
        let paths = crate::core::paths::AppPaths::from_root(dir);
        let db = crate::database::connect(&dir.join("test.db")).await.expect("db");
        let mut settings = crate::config::Settings::default();
        settings.storage.library_dir = dir.join("lib");
        settings.storage.download_dir = dir.join("dl");
        let http = Arc::new(crate::providers::http::Http::new(&settings.network, db.clone()).expect("http"));
        let state = AppState {
            paths,
            bangumi: crate::providers::bangumi::Bangumi::new(http.clone()),
            custom_rss: crate::providers::source::CustomRss::new(http.clone()),
            sites: crate::providers::sites::SiteSearch::new(http.clone()),
            http,
            db,
            minimize_to_tray: Default::default(),
            settings: RwLock::new(settings),
            log: crate::core::logging::LogHandle::for_test(),
            refresh_lock: Mutex::new(()),
            download_cleanup_lock: Mutex::new(()),
            engine: Arc::new(crate::downloader::engine::UnavailableEngine {
                reason: "测试".into(),
                failed: false,
            }),
            download_notify: Notify::new(),
            player: Default::default(),
        };
        Host::new(state, Box::new(Silent), None)
    }

    #[tokio::test]
    async fn unsubscribe_waits_for_download_cleanup_without_holding_refresh_lock() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let host = host(tmp.path()).await;
        sqlx::raw_sql("INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番'); INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, '番');")
            .execute(&host.db)
            .await
            .expect("seed");

        // 模拟下载循环正在整理：持有清理锁期间，取消追番必须等待，且不能先占住刷新锁
        let cleanup = host.download_cleanup_lock.lock().await;
        let task = tokio::spawn({
            let host = host.clone();
            async move { unsubscribe(&host, 1).await }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!task.is_finished(), "整理未结束时取消追番不应完成");
        assert!(host.refresh_lock.try_lock().is_ok(), "等待整理期间不应占用刷新锁");
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscription")
            .fetch_one(&host.db)
            .await
            .expect("count");
        assert_eq!(left, 1);

        drop(cleanup);
        task.await.expect("join").expect("unsubscribe");
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscription")
            .fetch_one(&host.db)
            .await
            .expect("count");
        assert_eq!(left, 0);
    }
}
