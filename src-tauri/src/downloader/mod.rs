pub mod engine;
#[cfg(aninest_lt)]
mod lt;
pub mod runner;
pub mod service;

use std::sync::Arc;

use crate::config::Settings;
use crate::core::paths::AppPaths;
use engine::{DownloadEngine, UnavailableEngine};

/// 创建下载内核。构建未包含 libtorrent 或内核启动失败时返回明确的不可用状态。
pub fn create_engine(paths: &AppPaths, settings: &Settings) -> Arc<dyn DownloadEngine> {
    #[cfg(aninest_lt)]
    {
        match lt::LibtorrentEngine::start(paths.runtime.join("torrents"), settings) {
            Ok(engine) => Arc::new(engine),
            Err(e) => {
                tracing::error!(error = %e, "下载内核启动失败");
                Arc::new(UnavailableEngine {
                    reason: format!("下载内核启动失败：{e}"),
                    failed: true,
                })
            }
        }
    }
    #[cfg(not(aninest_lt))]
    {
        let _ = (paths, settings);
        Arc::new(UnavailableEngine {
            reason: "当前构建未包含下载内核".into(),
            failed: false,
        })
    }
}
