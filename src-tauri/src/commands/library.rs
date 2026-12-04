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

pub async fn continue_watching(state: &Host) -> AppResult<Vec<MediaFile>> {
    Library { db: &state.db }.continue_watching(12).await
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
        return Err(crate::core::AppError::validation("path", "目录不存在"));
    }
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

/// 删除媒体文件（移入系统回收站，可恢复）。
pub async fn delete_media_file(state: &Host, id: i64) -> AppResult<()> {
    Library { db: &state.db }.delete_file(id).await?;
    state.emit(EVENT_LIBRARY_CHANGED);
    Ok(())
}

/// 只读检查上一季目录里的越界单集，列出建议归属，不移动文件
pub async fn audit_season_corrections(state: &Host) -> AppResult<Vec<CorrectionPreview>> {
    let library_dir = state.settings.read().await.storage.library_dir.clone();
    correction::audit(&state.db, &library_dir, &state.bangumi).await
}
