pub mod engine;
#[cfg(aninest_lt)]
mod lt;
pub mod runner;
pub mod service;
pub mod stream;

use std::sync::Arc;

use crate::config::Settings;
use crate::core::paths::AppPaths;
use engine::{DownloadEngine, UnavailableEngine};

/// 创建下载内核。构建未包含 libtorrent 或内核启动失败时返回明确的不可用状态。
/// `transfer_allowed` 为 false（在线追番模式、保存位置未就绪）时只登记原有断点、不开始传输，由下载循环逐项验证后再激活。
pub fn create_engine(paths: &AppPaths, settings: &Settings, transfer_allowed: bool) -> Arc<dyn DownloadEngine> {
    #[cfg(all(aninest_lt, not(target_os = "android")))]
    {
        match lt::LibtorrentEngine::start_with(paths.runtime.join("torrents"), settings, transfer_allowed) {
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
    #[cfg(any(not(aninest_lt), target_os = "android"))]
    {
        let _ = (paths, settings, transfer_allowed);
        Arc::new(UnavailableEngine {
            reason: "当前构建未包含下载内核".into(),
            failed: false,
        })
    }
}
