use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::downloader::runner::EVENT_LIBRARY_CHANGED;
use crate::library::service::{Library, LibraryEntry, MediaFile, ScanReport};
use crate::scheduler::EVENT_SUBSCRIPTIONS_CHANGED;
use crate::subscription::held;
use crate::subscription::service::SubscriptionService;

pub async fn list_library(state: &Host) -> AppResult<Vec<LibraryEntry>> {
    Library { db: &state.db }.entries().await
}

pub async fn list_library_files(state: &Host, anime_id: Option<i64>, title: String) -> AppResult<Vec<MediaFile>> {
    Library { db: &state.db }.files_of(anime_id, &title).await
}

pub async fn scan_library(state: &Host) -> AppResult<ScanReport> {
    let dir = state.settings.read().await.storage.library_dir.clone();
    tokio::fs::create_dir_all(&dir).await?;
    let mut report = {
        let _guard = state.download_cleanup_lock.lock().await;
        Library { db: &state.db }.scan(&dir, "scan").await?
    };
    report.followed = follow_matched(state, &report.anime_ids).await;
    state.emit(EVENT_LIBRARY_CHANGED);
    Ok(report)
}

/// 追番等于有文件：新登记的文件归到了番剧、而这部番还没追时自动追番。
/// 追番会按媒体库已有的集跳过，只下载缺的集（已完结的番可能用合集补齐）。返回新追的番剧数；
/// 某部追番失败只记日志，连不上 Bangumi 时剩下的不再尝试（下次登记新文件时还会再追）
async fn follow_matched(state: &Host, ids: &[i64]) -> usize {
    let svc = SubscriptionService::live(state);
    let mut seen = std::collections::BTreeSet::new();
    let mut followed = 0;
    for &id in ids {
        if !seen.insert(id) {
            continue;
        }
        match svc.find_by_anime(id).await {
            Ok(Some(_)) => continue,
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(id, error = %e, "查询追番状态失败");
                continue;
            }
        }
        match super::subscription::subscribe(state, id, None).await {
            Ok(_) => {
                tracing::info!(id, "有了本地文件，自动追番并补齐缺集");
                followed += 1;
            }
            Err(AppError::Validation {
                key: Some("episodeRangeRequired"),
                ..
            }) => {
                tracing::info!(id, "长番保留在媒体库，用户选定下载范围后再追番");
            }
            Err(e @ AppError::Network(_)) => {
                tracing::warn!(id, error = %e, "自动追番失败，其余的下次再试");
                break;
            }
            Err(e) => tracing::warn!(id, error = %e, "自动追番失败"),
        }
    }
    match held::release_complete(state, ids).await {
        Ok(true) => state.emit(EVENT_SUBSCRIPTIONS_CHANGED),
        Ok(false) => {}
        Err(e) => tracing::warn!(error = %e, "导入后更新待确认下载失败"),
    }
    followed
}

/// 导入本地番剧：原地登记所选文件夹，不移动、不修改文件（桌面版由系统对话框选目录后调用）。
pub async fn import_folder(state: &Host, path: std::path::PathBuf) -> AppResult<ScanReport> {
    if !path.is_dir() {
        return Err(crate::core::AppError::validation_t("path", "dirMissing", &[], "目录不存在"));
    }
    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    crate::core::path_guard::validate_local_business_path("path", &path, &state.paths.root)?;
    super::app::ensure_browsable("path", &path)?;
    let mut report = {
        let _guard = state.download_cleanup_lock.lock().await;
        Library { db: &state.db }.scan(&path, "import").await?
    };
    // 本地认不出的番去 Bangumi 搜索，结果明确的自动归属；拿不准的仍是「未识别」，由用户手动匹配
    let web = state.settings.read().await.network.bangumi_web;
    let (matched, unmatched, ids) = crate::library::auto_match::match_imported(&state.db, &state.bangumi, web, &path).await?;
    report.matched = matched;
    report.unmatched = unmatched;
    report.anime_ids.extend(ids);
    report.followed = follow_matched(state, &report.anime_ids).await;
    state.emit(EVENT_LIBRARY_CHANGED);
    Ok(report)
}

/// 网页版播放器回报的进度（桌面版由 mpv 回报）
pub async fn save_playback(state: &Host, id: i64, position: f64, duration: Option<f64>, finished: bool) -> AppResult<()> {
    Library { db: &state.db }.save_progress(id, position, duration, finished).await?;
    if finished {
        state.emit(EVENT_LIBRARY_CHANGED);
    }
    Ok(())
}

/// 删除媒体文件（移入系统回收站或媒体库的回收目录，可恢复）。
/// 追番等于有文件：删掉这部番的最后一个文件、且没有还在下载的集时一并取消追番。
/// 只有主动删除才这样做；暂时找不到的文件（比如网络盘没挂上）仍算有文件。
/// 返回 `Some(msg)` 表示文件已删掉，但自动取消追番失败的原因（供前端提示）。
pub async fn delete_media_file(state: &Host, id: i64, resume_only: Option<bool>) -> AppResult<Option<String>> {
    let _effects = state.gate.effects.read().await;
    let library_dir = state.settings.read().await.storage.library_dir.clone();
    let library = Library { db: &state.db };
    let anime_id = library.file(id).await?.anime_id;
    let result = {
        let _guard = state.download_cleanup_lock.lock().await;
        library.delete_file(id, &library_dir, resume_only.unwrap_or(false)).await
    };
    state.emit(EVENT_LIBRARY_CHANGED);
    result?;
    // 在线追番模式：删除最后一集只更新本地可用性，订阅保留
    let online = state.settings.read().await.general.watch_mode == crate::config::WatchMode::Online;
    if let Some(anime_id) = anime_id.filter(|_| !online) {
        // 文件已经删掉了：取消追番失败（例如下载内核没在运行）不把删除报成失败，但把原因带回前端提示
        if let Err(e) = unfollow_if_empty(state, anime_id).await {
            tracing::warn!(anime_id, error = %e, "文件已删光，但取消追番失败");
            return Ok(Some(e.to_string()));
        }
    }
    Ok(None)
}

async fn unfollow_if_empty(state: &Host, anime_id: i64) -> AppResult<()> {
    let _downloads_guard = state.download_cleanup_lock.lock().await;
    let _refresh_guard = state.refresh_lock.lock().await;
    if (Library { db: &state.db }).has_files(anime_id).await? {
        return Ok(());
    }
    let Some(sub) = SubscriptionService::live(state).find_by_anime(anime_id).await? else {
        return Ok(());
    };
    // 还有没整理进媒体库的下载（下载中、排队、刚下完）：新集马上就到，不算删光
    let pending: Option<(i64,)> = sqlx::query_as(
        "SELECT 1 FROM download_task WHERE (subscription_id = ? OR anime_id = ?) AND organized = 0 AND superseded = 0 AND state <> 'error' LIMIT 1",
    )
    .bind(sub.subscription.id)
    .bind(anime_id)
    .fetch_optional(&state.db)
    .await?;
    if pending.is_some() {
        return Ok(());
    }
    tracing::info!(anime_id, "这部番的文件已删光，取消追番");
    super::subscription::unsubscribe_locked(state, sub.subscription.id, false).await
}

/// 手动标记一组文件已看 / 未看
pub async fn set_watched(state: &Host, ids: Vec<i64>, watched: bool, all_versions: Option<bool>) -> AppResult<()> {
    Library { db: &state.db }.set_watched(&ids, watched, all_versions.unwrap_or(false)).await?;
    state.emit(EVENT_LIBRARY_CHANGED);
    Ok(())
}

/// 同一部番的上一集 / 下一集（网页版连播、切集；桌面版由 mpv 会话自己找）
pub async fn adjacent_media(state: &Host, id: i64, forward: bool) -> AppResult<Option<MediaFile>> {
    Library { db: &state.db }.adjacent_episode(id, forward).await
}

/// 把未识别的本地番剧手动匹配到 Bangumi 条目；只改归属，不移动文件。返回改动的文件数
pub async fn match_library_title(state: &Host, title: String, anime_id: i64) -> AppResult<u64> {
    let detail = state.bangumi.detail(anime_id).await?;
    SubscriptionService::live(state).upsert_anime(&detail.base).await?;
    let n = Library { db: &state.db }.match_title(&title, anime_id).await?;
    if n > 0 {
        follow_matched(state, &[anime_id]).await;
    }
    state.emit(EVENT_LIBRARY_CHANGED);
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn count(host: &Host, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .fetch_one(&host.db)
            .await
            .expect("count")
    }

    #[tokio::test]
    async fn deleting_the_last_file_unfollows() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let host = super::super::subscription::tests::host(tmp.path()).await;
        let dir = tmp.path().join("lib").join("番");
        std::fs::create_dir_all(&dir).expect("mkdir");
        sqlx::raw_sql("INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番'); INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, '番');")
            .execute(&host.db)
            .await
            .expect("seed");
        for ep in 1..=2 {
            let file = dir.join(format!("{ep:02}.mkv"));
            std::fs::write(&file, b"x").expect("write");
            sqlx::query("INSERT INTO media_file (id, anime_id, title, episode, path, size, source) VALUES (?, 1, '番', ?, ?, 1, 'download')")
                .bind(ep)
                .bind(ep)
                .bind(file.to_string_lossy().to_string())
                .execute(&host.db)
                .await
                .expect("media");
        }
        delete_media_file(&host, 1, None).await.expect("delete");
        assert_eq!(count(&host, "SELECT COUNT(*) FROM subscription").await, 1, "还剩文件时保留追番");
        sqlx::raw_sql("INSERT INTO download_task (id, subscription_id, anime_id, episode, title, torrent_url, tag, save_path) VALUES (1, 1, 1, 3, 't', 'u', 'tag', '/tmp')")
            .execute(&host.db)
            .await
            .expect("task");
        delete_media_file(&host, 2, None).await.expect("delete");
        assert_eq!(count(&host, "SELECT COUNT(*) FROM subscription").await, 1, "还有在下载的集时保留追番");
        sqlx::raw_sql("UPDATE download_task SET organized = 1")
            .execute(&host.db)
            .await
            .expect("organized");
        unfollow_if_empty(&host, 1).await.expect("unfollow");
        assert_eq!(
            count(&host, "SELECT COUNT(*) FROM subscription").await,
            0,
            "文件删光、也没有在下载的集时取消追番"
        );
    }

    #[tokio::test]
    async fn shows_already_followed_are_not_followed_again() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let host = super::super::subscription::tests::host(tmp.path()).await;
        sqlx::raw_sql("INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番'); INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, '番');")
            .execute(&host.db)
            .await
            .expect("seed");
        assert_eq!(follow_matched(&host, &[1, 1]).await, 0);
        assert_eq!(count(&host, "SELECT COUNT(*) FROM subscription").await, 1);
    }
}
