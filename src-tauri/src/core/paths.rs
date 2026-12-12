//! 应用数据目录。Windows 默认 `%LOCALAPPDATA%\AniNest\`。
//! 设置环境变量 `ANINEST_DATA_DIR` 可覆盖（用于测试或便携模式）。

use std::path::{Path, PathBuf};

use super::{AppError, AppResult};

pub const APP_DIR_NAME: &str = "AniNest";
pub const DATA_DIR_ENV: &str = "ANINEST_DATA_DIR";

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub root: PathBuf,
    pub config: PathBuf,
    pub database: PathBuf,
    pub cache: PathBuf,
    pub logs: PathBuf,
    pub runtime: PathBuf,
    pub backups: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> AppResult<Self> {
        #[cfg(target_os = "android")]
        if let Some(paths) = crate::android::PATHS.get() {
            return Ok(paths.clone());
        }
        let root = match std::env::var_os(DATA_DIR_ENV) {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => dirs::data_local_dir()
                .ok_or_else(|| AppError::Platform("无法定位本地应用数据目录".into()))?
                .join(APP_DIR_NAME),
        };
        Ok(Self::from_root(root))
    }

    pub fn from_root(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref().to_path_buf();
        Self {
            config: root.join("config"),
            database: root.join("database"),
            cache: root.join("cache"),
            logs: root.join("logs"),
            runtime: root.join("runtime"),
            backups: root.join("backups"),
            root,
        }
    }

    pub fn ensure(&self) -> AppResult<()> {
        for dir in [&self.config, &self.database, &self.cache, &self.logs, &self.runtime, &self.backups] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    pub fn database_file(&self) -> PathBuf {
        self.database.join("aninest.db")
    }

    /// 应用级引导配置文件（运行模式、远程连接列表、应用级通用偏好）
    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    pub fn bootstrap_file(&self) -> PathBuf {
        self.root.join("app-mode.json")
    }

    /// 远程客户端专属隔离目录：仅存客户端日志、缓存和运行时临时文件，不碰本地业务数据
    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    pub fn remote_paths(&self) -> RemotePaths {
        RemotePaths::from_root(self.root.join("remote"))
    }
}

/// 远程客户端模式专属数据目录（与本地模式严格隔离）
#[cfg(all(feature = "desktop", not(target_os = "android")))]
#[derive(Debug, Clone)]
pub struct RemotePaths {
    pub root: PathBuf,
    pub logs: PathBuf,
    pub cache: PathBuf,
    pub runtime: PathBuf,
}

#[cfg(all(feature = "desktop", not(target_os = "android")))]
impl RemotePaths {
    pub fn from_root(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref().to_path_buf();
        Self {
            logs: root.join("logs"),
            cache: root.join("cache"),
            runtime: root.join("runtime"),
            root,
        }
    }

    pub fn ensure(&self) -> AppResult<()> {
        for dir in [&self.logs, &self.cache, &self.runtime] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_all_subdirectories() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::from_root(tmp.path().join("中文 路径"));
        paths.ensure().expect("ensure");
        for dir in [&paths.config, &paths.database, &paths.cache, &paths.logs, &paths.runtime, &paths.backups] {
            assert!(dir.is_dir(), "{dir:?} should exist");
        }
    }
}
