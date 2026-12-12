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
    /// 首次运行：显示引导向导
    pub onboarding: bool,
}

pub async fn get_app_info(state: &Host) -> AppResult<AppInfo> {
    Ok(AppInfo {
        name: "AniNest",
        version: env!("CARGO_PKG_VERSION"),
        platform: std::env::consts::OS,
        mode: if cfg!(target_os = "android") {
            "android"
        } else if cfg!(feature = "desktop") {
            "desktop"
        } else {
            "server"
        },
        data_dir: state.paths.root.clone(),
        log_dir: state.paths.logs.clone(),
        onboarding: state.onboarding.load(std::sync::atomic::Ordering::Relaxed),
    })
}

/// 升级后的「更新内容」：上次运行的版本（不含）到当前版本（含）的 Release 更新说明
pub async fn get_release_notes(state: &Host, since: Option<String>) -> AppResult<Vec<ReleaseNotes>> {
    github_release::since(&state.http, since.as_deref(), env!("CARGO_PKG_VERSION")).await
}

/// 只允许打开应用已知的目录，前端无法传入任意路径（桌面版「打开目录」用）。
#[cfg(all(feature = "desktop", not(target_os = "android")))]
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

#[cfg(all(feature = "desktop", not(target_os = "android")))]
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

/// 网页版可浏览的根目录：`ANINEST_BROWSE_ROOT`，其次 `ANINEST_MEDIA_DIR`（Docker 镜像里为 /data），都没有时为用户主目录。
/// 桌面版用系统对话框，不限制。
pub fn browse_root() -> Option<PathBuf> {
    if cfg!(all(feature = "desktop", not(target_os = "android"))) {
        return None;
    }
    let root = ["ANINEST_BROWSE_ROOT", "ANINEST_MEDIA_DIR"]
        .iter()
        .find_map(|k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from))
        .or_else(dirs::home_dir)?;
    // 媒体根目录可能还没建：先建好，越界时才有地方可回
    let _ = std::fs::create_dir_all(&root);
    Some(std::fs::canonicalize(&root).unwrap_or(root))
}

/// 路径（或它最近的已存在上级）在根目录之内
pub fn within_root(root: &std::path::Path, path: &std::path::Path) -> bool {
    let mut dir = path.to_path_buf();
    loop {
        if let Ok(real) = std::fs::canonicalize(&dir) {
            return real.starts_with(root);
        }
        match dir.parent() {
            Some(p) => dir = p.to_path_buf(),
            None => return false,
        }
    }
}

/// 网页版：导入、浏览的目录必须在可浏览的根目录内
pub fn ensure_browsable(field: &str, path: &std::path::Path) -> AppResult<()> {
    match browse_root() {
        Some(root) if !within_root(&root, path) => Err(crate::core::AppError::validation_t(
            field,
            "dirOutsideRoot",
            &[("root", root.display().to_string())],
            format!("只能选择 {} 之内的目录", root.display()),
        )),
        _ => Ok(()),
    }
}

/// 网页版选择目录：列出服务器上某目录的子目录（不含隐藏目录）。没有图形界面时代替系统对话框。
/// 只能浏览 [`browse_root`] 之内的目录，越界时回到根目录。
pub async fn list_dirs(state: &Host, path: Option<PathBuf>) -> AppResult<DirListing> {
    let root = browse_root();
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
        if let Some(root) = &root {
            dir = std::fs::canonicalize(&dir).unwrap_or(dir);
            if !dir.starts_with(root) {
                dir = root.clone();
            }
        }
        let at_root = root.as_ref().is_some_and(|r| *r == dir);
        let mut dirs: Vec<String> = std::fs::read_dir(&dir)?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.') && !n.starts_with('@') && !n.starts_with('#'))
            .collect();
        dirs.sort();
        Ok(DirListing {
            parent: if at_root { None } else { dir.parent().map(PathBuf::from) },
            path: dir,
            dirs,
        })
    })
    .await
    .map_err(|e| crate::core::AppError::Platform(e.to_string()))??;
    Ok(listing)
}

#[cfg(test)]
mod tests {
    use super::within_root;

    #[test]
    fn checks_paths_within_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap().join("media");
        std::fs::create_dir_all(root.join("Anime")).unwrap();
        assert!(within_root(&root, &root.join("Anime")));
        // 还不存在的子目录按已存在的上级判断
        assert!(within_root(&root, &root.join("Anime/new/deeper")));
        assert!(!within_root(&root, &root.join("../")));
        assert!(!within_root(&root, tmp.path()));
        assert!(!within_root(&root, std::path::Path::new("/")));
    }
}
