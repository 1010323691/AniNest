use std::path::PathBuf;

use serde::Serialize;

use crate::core::AppResult;
use crate::core::host::Host;
use crate::providers::github_release::{self, ReleaseNotes};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: &'static str,
    pub version: &'static str,
    pub platform: &'static str,
    /// `desktop`：桌面窗口；`server`：NAS / Docker 上的网页服务
    pub mode: &'static str,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    /// 服务端版设置了访问密码：复制给外部播放器的链接需要另填凭据
    pub password_protected: bool,
}

pub async fn get_app_info(state: &Host) -> AppResult<AppInfo> {
    Ok(AppInfo {
        name: "AniNest",
        version: env!("CARGO_PKG_VERSION"),
        platform: std::env::consts::OS,
        mode: if cfg!(feature = "desktop") { "desktop" } else { "server" },
        data_dir: state.paths.root.clone(),
        log_dir: state.paths.logs.clone(),
        password_protected: !cfg!(feature = "desktop") && std::env::var("ANINEST_PASSWORD").is_ok_and(|p| !p.is_empty()),
    })
}

/// 升级后的「更新内容」：上次运行的版本（不含）到当前版本（含）的 Release 更新说明
pub async fn get_release_notes(state: &Host, since: Option<String>) -> AppResult<Vec<ReleaseNotes>> {
    github_release::since(&state.http, since.as_deref(), env!("CARGO_PKG_VERSION")).await
}

/// 只允许打开应用已知的目录，前端无法传入任意路径（桌面版「打开目录」用）。
#[cfg(feature = "desktop")]
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Location {
    Data,
    Logs,
    Download,
    Library,
    /// mpv 截图（`s` 键）保存目录
    Screenshots,
}

#[cfg(feature = "desktop")]
pub async fn location_path(state: &Host, location: Location) -> PathBuf {
    match location {
        Location::Data => state.paths.root.clone(),
        Location::Logs => state.paths.logs.clone(),
        Location::Download => state.settings.read().await.storage.download_dir.clone(),
        Location::Library => state.settings.read().await.storage.library_dir.clone(),
        Location::Screenshots => crate::player::default_screenshot_dir().unwrap_or_else(|| state.paths.root.join("screenshots")),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirListing {
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    pub dirs: Vec<String>,
}

/// 网页版选择目录：列出服务器上某目录的子目录（不含隐藏目录）。没有图形界面时代替系统对话框。
pub async fn list_dirs(state: &Host, path: Option<PathBuf>) -> AppResult<DirListing> {
    let path = match path.filter(|p| p.is_absolute()) {
        Some(p) => p,
        None => state
            .settings
            .read()
            .await
            .storage
            .library_dir
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/")),
    };
    let listing = tokio::task::spawn_blocking(move || -> AppResult<DirListing> {
        let mut dir = path;
        // 目录还不存在时向上找已存在的父目录
        while !dir.is_dir() {
            match dir.parent() {
                Some(p) => dir = p.to_path_buf(),
                None => break,
            }
        }
        let mut dirs: Vec<String> = std::fs::read_dir(&dir)?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.') && !n.starts_with('@') && !n.starts_with('#'))
            .collect();
        dirs.sort();
        Ok(DirListing {
            parent: dir.parent().map(PathBuf::from),
            path: dir,
            dirs,
        })
    })
    .await
    .map_err(|e| crate::core::AppError::Platform(e.to_string()))??;
    Ok(listing)
}
