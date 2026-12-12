//! 在线播放内核抽象：与资源库下载内核（[`super::engine::DownloadEngine`]）分开的独立会话。
//! 方法都是同步阻塞调用，由 [`crate::online::stream`] 放在阻塞线程里执行。

use std::path::Path;
use std::sync::Arc;

use crate::config::Settings;
use crate::core::AppResult;

pub enum StreamSource<'a> {
    File(&'a [u8]),
    Magnet(&'a str),
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamFile {
    pub index: i32,
    pub path: String,
    pub size: i64,
    /// 在整个种子数据中的偏移（含填充文件）
    pub offset: i64,
    pub pad: bool,
    pub wanted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamMeta {
    pub has_metadata: bool,
    pub has_web_seeds: bool,
    pub name: String,
    pub piece_length: i64,
    pub num_pieces: i32,
    pub last_piece_size: i64,
    pub files: Vec<StreamFile>,
    pub payload: i64,
    pub download_rate: i64,
    pub upload_rate: i64,
    pub peers: i32,
    pub seeds: i32,
    pub error: Option<String>,
    pub save_path: String,
}

impl StreamMeta {
    /// 文件内 [start, end) 字节覆盖的分片范围（闭区间）
    pub fn pieces_for(&self, file: &StreamFile, start: i64, end: i64) -> Option<(i32, i32)> {
        if self.piece_length <= 0 || end <= start {
            return None;
        }
        let first = (file.offset + start) / self.piece_length;
        let last = (file.offset + end - 1) / self.piece_length;
        Some((first as i32, (last as i32).min(self.num_pieces - 1)))
    }

    /// 分片 p 在文件内对应的字节范围 [start, end)
    pub fn piece_range_in_file(&self, file: &StreamFile, piece: i32) -> (i64, i64) {
        let start = i64::from(piece) * self.piece_length - file.offset;
        let size = if piece == self.num_pieces - 1 {
            self.last_piece_size
        } else {
            self.piece_length
        };
        (start.max(0), (start + size).min(file.size))
    }
}

pub trait StreamBackend: Send + Sync {
    /// 加入种子，只取元数据、不下载任何文件；返回规范化的小写 info hash。重复加入返回同一 hash
    fn add(&self, source: StreamSource<'_>, save_path: &Path) -> AppResult<String>;
    fn meta(&self, hash: &str) -> AppResult<StreamMeta>;
    /// [first, last] 分片是否已下载并通过校验
    fn have(&self, hash: &str, first: i32, last: i32) -> AppResult<Vec<bool>>;
    /// 只下载这些文件（其余优先级 0）
    fn set_files(&self, hash: &str, wanted: &[i32]) -> AppResult<()>;
    /// 替换紧急分片：清除旧截止时间后设置这些
    fn set_deadlines(&self, hash: &str, pieces: &[i32], deadlines: &[i32]) -> AppResult<()>;
    /// 仅停止请求新分片，保留连接并继续分享已校验的分片。
    fn set_upload_only(&self, hash: &str, upload_only: bool) -> AppResult<()>;
    fn remove(&self, hash: &str, delete_files: bool) -> AppResult<()>;
    /// 宿主分配给在线内核的速率（字节/秒，0 不限）
    fn set_rates(&self, settings: &Settings, download_rate: i32, upload_rate: i32) -> AppResult<()>;
    fn shutdown(&self);
}

/// 启动在线播放内核；构建未包含 libtorrent 时返回 None（在线追番不可用）
pub fn start(settings: &Settings, download_rate: i32, upload_rate: i32) -> AppResult<Option<Arc<dyn StreamBackend>>> {
    #[cfg(aninest_lt)]
    {
        Ok(Some(Arc::new(super::lt::stream::LtStream::start(settings, download_rate, upload_rate)?)))
    }
    #[cfg(not(aninest_lt))]
    {
        let _ = (settings, download_rate, upload_rate);
        Ok(None)
    }
}
