//! 在线播放用的独立 libtorrent 会话：与资源库内核分开的任务、优先级、断点与删除权限。
//! 监听随机端口且不做端口映射（固定端口留给资源库内核）；所有调用都可能阻塞，调用方放在阻塞线程里执行

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use cxx::UniquePtr;

use super::ffi::bridge as lt;
use super::{ffi_err, to_lt_settings};
use crate::config::Settings;
use crate::core::{AppError, AppResult};
use crate::downloader::stream::{StreamBackend, StreamFile, StreamMeta, StreamSource};

struct Inner {
    session: UniquePtr<lt::Session>,
}

pub struct LtStream {
    inner: Arc<Inner>,
    stop: Arc<AtomicBool>,
    pump: std::sync::Mutex<Option<JoinHandle<()>>>,
}

impl LtStream {
    pub fn start(settings: &Settings, download_rate: i32, upload_rate: i32) -> AppResult<Self> {
        let mut s = to_lt_settings(settings);
        s.listen_port = 0;
        s.port_mapping = false;
        s.download_rate = download_rate;
        s.upload_rate = upload_rate;
        let session = lt::new_session(&s).map_err(ffi_err)?;
        let inner = Arc::new(Inner { session });
        let stop = Arc::new(AtomicBool::new(false));
        let pump = {
            let (inner, stop) = (inner.clone(), stop.clone());
            std::thread::Builder::new().name("aninest-stream-pump".into()).spawn(move || {
                // 只需排空事件队列：在线缓存不保存断点
                while !stop.load(Ordering::Acquire) {
                    let _ = inner.session.pump(500);
                }
            })?
        };
        tracing::info!(port = inner.session.listen_port().unwrap_or(0), "在线播放内核已启动");
        Ok(Self {
            inner,
            stop,
            pump: std::sync::Mutex::new(Some(pump)),
        })
    }
}

impl StreamBackend for LtStream {
    fn add(&self, source: StreamSource<'_>, save_path: &Path) -> AppResult<String> {
        let save = save_path
            .to_str()
            .ok_or_else(|| AppError::validation("savePath", "缓存路径包含无法识别的字符"))?;
        let hash = match source {
            StreamSource::File(b) => self.inner.session.stream_add(b, "", save),
            StreamSource::Magnet(m) => self.inner.session.stream_add(&[], m, save),
        }
        .map_err(ffi_err)?;
        Ok(hash.to_ascii_lowercase())
    }

    fn meta(&self, hash: &str) -> AppResult<StreamMeta> {
        let i = self.inner.session.stream_info(hash).map_err(ffi_err)?;
        Ok(StreamMeta {
            has_metadata: i.has_metadata,
            has_web_seeds: i.has_web_seeds,
            name: i.name,
            piece_length: i64::from(i.piece_length),
            num_pieces: i.num_pieces,
            last_piece_size: i64::from(i.last_piece_size),
            files: i
                .files
                .into_iter()
                .map(|f| StreamFile {
                    index: f.index,
                    path: f.path,
                    size: f.size,
                    offset: f.offset,
                    pad: f.pad,
                    wanted: f.priority > 0,
                })
                .collect(),
            payload: i.payload,
            download_rate: i.download_rate,
            upload_rate: i.upload_rate,
            peers: i.num_peers,
            seeds: i.num_seeds,
            error: (!i.error.is_empty()).then_some(i.error),
            save_path: i.save_path,
        })
    }

    fn have(&self, hash: &str, first: i32, last: i32) -> AppResult<Vec<bool>> {
        Ok(self
            .inner
            .session
            .stream_have(hash, first, last)
            .map_err(ffi_err)?
            .into_iter()
            .map(|b| b != 0)
            .collect())
    }

    fn set_files(&self, hash: &str, wanted: &[i32]) -> AppResult<()> {
        self.inner.session.stream_files(hash, wanted).map_err(ffi_err)
    }

    fn set_deadlines(&self, hash: &str, pieces: &[i32], deadlines: &[i32]) -> AppResult<()> {
        self.inner.session.stream_deadlines(hash, pieces, deadlines).map_err(ffi_err)
    }

    fn set_upload_only(&self, hash: &str, upload_only: bool) -> AppResult<()> {
        self.inner.session.stream_upload_only(hash, upload_only).map_err(ffi_err)
    }

    fn remove(&self, hash: &str, delete_files: bool) -> AppResult<()> {
        self.inner.session.remove(hash, delete_files).map_err(ffi_err)
    }

    fn set_rates(&self, settings: &Settings, download_rate: i32, upload_rate: i32) -> AppResult<()> {
        let mut s = to_lt_settings(settings);
        s.listen_port = 0;
        s.port_mapping = false;
        s.download_rate = download_rate;
        s.upload_rate = upload_rate;
        self.inner.session.apply_settings(&s).map_err(ffi_err)
    }

    fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.pump.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = h.join();
        }
        let _ = self.inner.session.pause_session();
    }
}
