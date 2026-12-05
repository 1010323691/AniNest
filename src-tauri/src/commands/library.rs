use crate::core::AppResult;
use crate::core::host::Host;
use crate::downloader::runner::EVENT_LIBRARY_CHANGED;
use crate::library::correction::{self, CorrectionPreview};
use crate::library::service::{Library, LibraryEntry, MediaFile, ScanReport};

pub async fn list_library(state: &Host) -> AppResult<Vec<LibraryEntry>> {
    Library { db: &state.db }.entries().await
}

pub async fn list_library_files(state: &Host, anime_id: Option<i64>, title: String) -> AppResult<Vec<MediaFile>> {
    Library { db: &state.db }.files_of(anime_id, &title).await
}

pub async fn scan_library(state: &Host) -> AppResult<ScanReport> {
    let dir = state.settings.read().await.storage.library_dir.clone();
    tokio::fs::create_dir_all(&dir).await?;
    let report = Library { db: &state.db }.scan(&dir, "scan").await?;
    state.emit(EVENT_LIBRARY_CHANGED);
    Ok(report)
}

/// 导入本地番剧：原地登记所选文件夹，不移动、不修改文件（桌面版由系统对话框选目录后调用）。
pub async fn import_folder(state: &Host, path: std::path::PathBuf) -> AppResult<ScanReport> {
    if !path.is_dir() {
        return Err(crate::core::AppError::validation_t("path", "dirMissing", &[], "目录不存在"));
    }
    super::app::ensure_browsable("path", &path)?;
    let report = Library { db: &state.db }.scan(&path, "import").await?;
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
pub async fn delete_media_file(state: &Host, id: i64) -> AppResult<()> {
    let library_dir = state.settings.read().await.storage.library_dir.clone();
    Library { db: &state.db }.delete_file(id, &library_dir).await?;
    state.emit(EVENT_LIBRARY_CHANGED);
    Ok(())
}

/// 只读检查上一季目录里的越界单集，列出建议归属，不移动文件
pub async fn audit_season_corrections(state: &Host) -> AppResult<Vec<CorrectionPreview>> {
    let library_dir = state.settings.read().await.storage.library_dir.clone();
    correction::audit(&state.db, &library_dir, &state.bangumi).await
}

/// 手动标记一组文件已看 / 未看
pub async fn set_watched(state: &Host, ids: Vec<i64>, watched: bool) -> AppResult<()> {
    Library { db: &state.db }.set_watched(&ids, watched).await?;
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
    crate::subscription::service::SubscriptionService { db: &state.db }
        .upsert_anime(&detail.base)
        .await?;
    let n = Library { db: &state.db }.match_title(&title, anime_id).await?;
    state.emit(EVENT_LIBRARY_CHANGED);
    Ok(n)
}
