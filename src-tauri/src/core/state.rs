use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64};

use sqlx::SqlitePool;
use tokio::sync::{Mutex, Notify, RwLock};

use super::logging::LogHandle;
use super::paths::AppPaths;
use crate::config::Settings;
use crate::downloader::engine::DownloadEngine;
use crate::providers::bangumi::Bangumi;
use crate::providers::http::Http;
use crate::providers::source::CustomRss;

pub struct AppState {
    pub paths: AppPaths,
    pub db: SqlitePool,
    pub settings: RwLock<Settings>,
    pub log: LogHandle,
    /// 关闭窗口时是否留在托盘；窗口事件在主线程读取，避免阻塞锁
    pub minimize_to_tray: AtomicBool,
    /// 首次运行、尚未完成引导：界面显示引导向导
    pub onboarding: AtomicBool,
    /// 界面最近一次调用命令的时刻（Unix 秒），启动时记为启动时刻；
    /// 长时间没人打开界面（例如 NAS 上常开）时后台不再预加载番剧列表
    pub ui_active_at: AtomicI64,
    pub http: Arc<Http>,
    pub bangumi: Bangumi,
    pub custom_rss: CustomRss,
    pub sites: crate::providers::sites::SiteSearch,
    /// 订阅刷新互斥锁，保证同一时刻只有一个刷新流程
    pub refresh_lock: Mutex<()>,
    /// 下载任务入队、入库与移除任务、挪动媒体库文件互斥。与刷新锁同时需要时先取本锁。
    pub download_cleanup_lock: Mutex<()>,
    pub engine: Arc<dyn DownloadEngine>,
    /// 唤醒下载循环（例如有新资源被选中时）
    pub download_notify: Notify,
    pub(crate) library_probes: crate::subscription::speed::Queue,
    pub player: crate::player::session::Player,
    /// 自动下载闸门（业务模式与保存位置是否就绪）
    pub gate: super::policy::Gate,
    /// 在线播放会话（独立 BT 内核按需启动）
    pub online: std::sync::Arc<crate::online::stream::Manager>,
}
