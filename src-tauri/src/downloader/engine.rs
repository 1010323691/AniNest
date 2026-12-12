//! 下载内核抽象。应用层（任务流转、去重、整理）只依赖此接口，
//! 具体实现为内嵌的 libtorrent-rasterbar（见 docs/dev/adr/0003-embedded-libtorrent.md）。

use std::path::Path;

use async_trait::async_trait;
use serde::Serialize;

use crate::config::Settings;
use crate::core::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum EngineStatus {
    /// 当前构建未包含下载内核
    Unavailable {
        reason: String,
    },
    Running {
        version: String,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum TorrentState {
    Checking,
    Downloading,
    Paused,
    Seeding,
    Finished,
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TorrentInfo {
    /// 小写十六进制 info hash（v1）
    pub hash: String,
    pub name: String,
    pub tag: String,
    pub state: TorrentState,
    pub progress: f64,
    pub total_size: i64,
    pub downloaded: i64,
    pub dl_speed: i64,
    pub up_speed: i64,
    /// 秒；未知时为 None
    pub eta: Option<i64>,
    pub save_path: String,
    /// 在内核的自动队列中等待，尚未开始传输
    pub queued: bool,
    /// 受内核自动队列管理（计入同时下载数）；换源的额外来源为 false
    pub managed: bool,
    /// 所选文件已全部下载并通过校验（判定「完成」以此为准，而不是进度数值）
    pub finished: bool,
    pub peers: PeerStats,
}

/// 连接、做种与 tracker 状态（界面展示与做种上限判断用）
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerStats {
    /// 已连接的做种者数
    pub seeds: i32,
    /// 已连接的 peer 总数（含做种者）
    pub peers: i32,
    /// tracker 汇报的整个种子群做种者数，未知时为 None
    pub swarm_seeds: Option<i32>,
    /// tracker 汇报的整个种子群下载者数，未知时为 None
    pub swarm_peers: Option<i32>,
    /// 累计上传字节（重启不清零）
    pub uploaded: i64,
    /// 累计做种时长（秒）
    pub seeding_secs: i64,
    pub tracker: TrackerStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum TrackerStatus {
    /// 有 tracker 正常工作
    Working { url: String },
    /// tracker 全部汇报失败（只靠 DHT / PEX 找 peer）
    Error { message: String },
    /// 还没有汇报结果，或种子不带 tracker
    #[default]
    None,
}

impl PeerStats {
    /// 分享率 = 累计上传 / 种子大小
    pub fn ratio(&self, size: i64) -> f64 {
        if size > 0 { self.uploaded as f64 / size as f64 } else { 0.0 }
    }
}

/// BT 监听端口与连通性
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetStatus {
    /// 实际监听的端口，0 表示监听失败
    pub listen_port: u16,
    pub listen_error: Option<String>,
    /// UPnP / NAT-PMP 映射成功的外部端口
    pub mapped_port: Option<u16>,
    pub mapping_error: Option<String>,
    /// 收到过外部 peer 的主动连接：端口可从外网访问
    pub reachable: bool,
    /// 端口由 `ANINEST_BT_PORT`（Docker 版）指定，设置里的监听端口不生效
    pub port_locked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TorrentFile {
    /// 相对保存目录的路径
    pub path: String,
    pub size: i64,
    pub progress: f64,
    /// 内核中的文件序号，设置优先级时使用
    pub index: i32,
    /// 是否下载（优先级不为 0）
    pub wanted: bool,
}

#[cfg(test)]
impl TorrentFile {
    pub fn new(path: impl Into<String>, size: i64, progress: f64) -> Self {
        Self {
            path: path.into(),
            size,
            progress,
            index: 0,
            wanted: true,
        }
    }
}

pub enum TorrentSource<'a> {
    /// .torrent 文件内容
    File(&'a [u8]),
    Magnet(&'a str),
}

pub enum ProbeAction<'a> {
    Adopt(&'a str),
    Discard,
    KeepFiles,
}

#[derive(Debug, Clone)]
pub struct ProbeProgress {
    pub hash: String,
    pub verified: i64,
    pub total: i64,
    pub finished: bool,
    pub failed: bool,
}

#[async_trait]
pub trait DownloadEngine: Send + Sync {
    async fn status(&self) -> EngineStatus;
    /// 添加任务，返回 info hash。重复添加同一种子视为成功。
    async fn add(&self, source: TorrentSource<'_>, save_path: &Path, tag: &str) -> AppResult<String>;
    /// Candidates are private until the normal dispatcher claims the exact task directory.
    async fn probe_begin(&self, _source: TorrentSource<'_>, _path: &str) -> AppResult<()> {
        Err(AppError::Platform("下载内核不支持测速".into()))
    }
    async fn probe_files(&self, _path: &str) -> AppResult<Vec<TorrentFile>> {
        Ok(Vec::new())
    }
    async fn probe_plan(&self, _path: &str, _skip: Vec<i32>) -> AppResult<()> {
        Ok(())
    }
    async fn probe_status(&self, _path: &str) -> AppResult<Option<ProbeProgress>> {
        Ok(None)
    }
    async fn probe_hold(&self, _path: &str, _blocked: bool) -> AppResult<()> {
        Ok(())
    }
    async fn probe_end(&self, _path: &str, _action: ProbeAction<'_>) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn torrents(&self) -> AppResult<Vec<TorrentInfo>>;
    async fn files(&self, hash: &str) -> AppResult<Vec<TorrentFile>>;
    async fn pause(&self, hash: &str) -> AppResult<()>;
    async fn resume(&self, hash: &str) -> AppResult<()>;
    /// 移到自动队列末尾，把活跃下载名额让给其他任务
    async fn set_extra(&self, _hash: &str, _extra: bool) -> AppResult<()> {
        Ok(())
    }
    async fn remove(&self, hash: &str, delete_files: bool) -> AppResult<()>;
    /// 设置哪些文件要下载：`skip` 中的文件序号不下载，其余照常
    async fn set_skipped_files(&self, _hash: &str, _skip: &[i32]) -> AppResult<()> {
        Ok(())
    }
    /// 监听端口与连通性；内核不可用时为 None
    async fn net_status(&self) -> Option<NetStatus> {
        None
    }
    async fn apply_settings(&self, settings: &Settings) -> AppResult<()>;
    /// 保存断点数据并关闭会话
    async fn shutdown(&self);
}

/// 构建未包含下载内核或内核启动失败时使用：所有操作返回明确的错误，不做任何假装。
pub struct UnavailableEngine {
    pub reason: String,
    /// true 表示内核存在但启动失败
    pub failed: bool,
}

#[async_trait]
impl DownloadEngine for UnavailableEngine {
    async fn status(&self) -> EngineStatus {
        if self.failed {
            EngineStatus::Error { message: self.reason.clone() }
        } else {
            EngineStatus::Unavailable { reason: self.reason.clone() }
        }
    }
    async fn add(&self, _: TorrentSource<'_>, _: &Path, _: &str) -> AppResult<String> {
        Err(self.err())
    }
    async fn torrents(&self) -> AppResult<Vec<TorrentInfo>> {
        Err(self.err())
    }
    async fn files(&self, _: &str) -> AppResult<Vec<TorrentFile>> {
        Err(self.err())
    }
    async fn pause(&self, _: &str) -> AppResult<()> {
        Err(self.err())
    }
    async fn resume(&self, _: &str) -> AppResult<()> {
        Err(self.err())
    }
    async fn remove(&self, _: &str, _: bool) -> AppResult<()> {
        Err(self.err())
    }
    async fn apply_settings(&self, _: &Settings) -> AppResult<()> {
        Ok(())
    }
    async fn shutdown(&self) {}
}

impl UnavailableEngine {
    fn err(&self) -> AppError {
        AppError::Platform(format!("下载内核不可用：{}", self.reason))
    }
}

/// 校验下载到的 .torrent 内容（bencode 字典且大小合理），防止把 HTML 错误页当种子。
pub fn validate_torrent_bytes(bytes: &[u8]) -> AppResult<()> {
    if bytes.len() > 20 * 1024 * 1024 {
        return Err(AppError::validation("torrent", "种子文件过大"));
    }
    if bytes.first() != Some(&b'd') || bytes.last() != Some(&b'e') || !bytes.windows(6).any(|w| w == b"4:info") {
        return Err(AppError::validation("torrent", "下载到的不是有效的种子文件"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_torrent_bytes() {
        assert!(validate_torrent_bytes(b"d8:announce3:url4:infod4:name1:xee").is_ok());
        assert!(validate_torrent_bytes(b"<html>error</html>").is_err());
        assert!(validate_torrent_bytes(b"").is_err());
    }
}
