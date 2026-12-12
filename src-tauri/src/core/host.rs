//! 运行宿主：桌面版（Tauri 窗口）与服务端版（NAS / Docker 网页访问）共用的后台上下文。
//! 业务代码只依赖这里的状态、事件推送与后台任务调度，不直接依赖 Tauri。

use std::future::Future;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::state::AppState;

/// 随运行形态变化的能力：桌面版走 Tauri（事件、开机启动），服务端版走 SSE
pub trait Platform: Send + Sync {
    /// 把事件名推送给界面
    fn emit(&self, event: &'static str);

    /// 开机启动（只有桌面版支持）
    fn set_launch_at_login(&self, _enabled: bool) -> super::AppResult<()> {
        Ok(())
    }

    /// 弹出系统通知（只有桌面版支持）
    fn system_notify(&self, _title: &str, _body: &str) -> super::AppResult<()> {
        Err(super::AppError::Platform("服务端版没有系统通知，请使用其他推送渠道".into()))
    }
    /// 界面语言变化（桌面版据此重建托盘菜单）
    fn set_language(&self, _language: crate::config::Language) {}
}

struct Inner {
    state: AppState,
    platform: Box<dyn Platform>,
    /// 唤醒订阅调度器立即刷新全部订阅
    refresh_all: Notify,
    /// 应用退出时取消后台循环
    cancel: CancellationToken,
    /// 随应用分发的资源目录（内置播放器所在位置）；服务端版没有
    resource_dir: Option<PathBuf>,
}

#[derive(Clone)]
pub struct Host(Arc<Inner>);

impl Host {
    pub fn new(state: AppState, platform: Box<dyn Platform>, resource_dir: Option<PathBuf>) -> Self {
        Self(Arc::new(Inner {
            state,
            platform,
            refresh_all: Notify::new(),
            cancel: CancellationToken::new(),
            resource_dir,
        }))
    }

    pub fn emit(&self, event: &'static str) {
        self.0.platform.emit(event);
    }

    pub fn platform(&self) -> &dyn Platform {
        self.0.platform.as_ref()
    }

    pub fn resource_dir(&self) -> Option<&std::path::Path> {
        self.0.resource_dir.as_deref()
    }

    pub fn cancel_token(&self) -> &CancellationToken {
        &self.0.cancel
    }

    pub fn refresh_signal(&self) -> &Notify {
        &self.0.refresh_all
    }

    /// 立即刷新全部订阅（合并重复触发）
    pub fn trigger_refresh(&self) {
        self.0.refresh_all.notify_one();
    }

    /// 在后台运行异步任务
    pub fn spawn<F>(fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        #[cfg(feature = "desktop")]
        tauri::async_runtime::spawn(fut);
        #[cfg(not(feature = "desktop"))]
        tokio::spawn(fut);
    }

    /// 退出前：停止后台循环、关闭播放器与下载内核、关闭数据库
    pub async fn shutdown(&self) {
        self.0.cancel.cancel();
        // 先关闭在线准入、撤销租约并唤醒等待中的读取，再停播放器与内核
        self.online.shutdown().await;
        self.player.stop().await;
        self.library_probes.drain().await;
        self.engine.shutdown().await;
        self.db.close().await;
    }
}

impl Deref for Host {
    type Target = AppState;

    fn deref(&self) -> &AppState {
        &self.0.state
    }
}
