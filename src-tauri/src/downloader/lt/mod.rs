//! 内嵌 libtorrent 下载内核（ADR 0003）。
//!
//! - 所有 FFI 调用都可能阻塞（与内核网络线程同步往返），统一放到 `spawn_blocking` 执行；
//! - 独立线程循环取内核事件：断点数据写盘、任务移除后清理断点文件、记录错误；
//! - 断点数据与任务标签保存在 `runtime/torrents/`，启动时恢复。

mod ffi;
pub mod stream;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use cxx::UniquePtr;

use self::ffi::bridge as lt;
use super::engine::{DownloadEngine, EngineStatus, NetStatus, PeerStats, TorrentFile, TorrentInfo, TorrentSource, TorrentState, TrackerStatus};
use crate::config::Settings;
use crate::core::{AppError, AppResult};

pub(super) use self::ffi::bridge::source_hash;

fn torrent_files(files: Vec<lt::LtFile>) -> Vec<TorrentFile> {
    files
        .into_iter()
        .map(|f| TorrentFile {
            progress: if f.size > 0 { f.done as f64 / f.size as f64 } else { 1.0 },
            path: f.path,
            size: f.size,
            index: f.index,
            wanted: f.priority > 0,
        })
        .collect()
}

const RESUME_EXT: &str = "fastresume";
const TAGS_FILE: &str = "tags.json";
/// 定期保存有变化的断点数据
const SAVE_INTERVAL: Duration = Duration::from_secs(60);
/// 定期请求会话统计，更新「端口可从外网访问」状态
const STATS_INTERVAL: Duration = Duration::from_secs(30);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);
/// 做种与总活跃数不限（-1）：慢速任务计入名额后，没人下载的做种任务也会占名额，
/// 限制后多出的已完成任务会被内核排队、停止上传。队列只用来限制同时下载数
const UNLIMITED: i32 = -1;

struct Inner {
    session: UniquePtr<lt::Session>,
    resume_dir: PathBuf,
    tags: Mutex<HashMap<String, String>>,
    closed: AtomicBool,
}

pub struct LibtorrentEngine {
    inner: Arc<Inner>,
    version: String,
    pump: Mutex<Option<JoinHandle<()>>>,
    pump_stop: Arc<AtomicBool>,
}

pub(super) fn ffi_err(e: cxx::Exception) -> AppError {
    AppError::Platform(e.what().to_owned())
}

impl LibtorrentEngine {
    #[cfg(test)]
    pub fn start(resume_dir: PathBuf, settings: &Settings) -> AppResult<Self> {
        Self::start_with(resume_dir, settings, true)
    }

    /// `transfer_allowed` 为 false 时断点任务以暂停状态登记（不进自动队列），不产生任何传输
    pub fn start_with(resume_dir: PathBuf, settings: &Settings, transfer_allowed: bool) -> AppResult<Self> {
        fs::create_dir_all(&resume_dir)?;
        let session = lt::new_session(&to_lt_settings(settings)).map_err(ffi_err)?;
        let tags = load_tags(&resume_dir);
        let inner = Arc::new(Inner {
            session,
            resume_dir,
            tags: Mutex::new(tags),
            closed: AtomicBool::new(false),
        });
        let restored = inner.restore(transfer_allowed);
        let version = format!("libtorrent {}", lt::lt_version());
        tracing::info!(%version, restored, port = inner.session.listen_port().unwrap_or(0), "下载内核已启动");

        let pump_stop = Arc::new(AtomicBool::new(false));
        let pump = {
            let inner = inner.clone();
            let stop = pump_stop.clone();
            std::thread::Builder::new()
                .name("aninest-lt-pump".into())
                .spawn(move || pump_loop(&inner, &stop))?
        };
        Ok(Self {
            inner,
            version,
            pump: Mutex::new(Some(pump)),
            pump_stop,
        })
    }

    async fn call<T, F>(&self, f: F) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&Inner) -> AppResult<T> + Send + 'static,
    {
        if self.inner.closed.load(Ordering::Acquire) {
            return Err(AppError::Platform("下载内核已关闭".into()));
        }
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || f(&inner))
            .await
            .map_err(|e| AppError::Platform(format!("下载内核调用失败：{e}")))?
    }
}

impl Inner {
    fn resume_file(&self, hash: &str) -> PathBuf {
        self.resume_dir.join(format!("{hash}.{RESUME_EXT}"))
    }

    /// 从断点文件恢复任务，返回恢复数量。损坏的文件改名保留，便于排查。
    fn restore(&self, transfer_allowed: bool) -> usize {
        let Ok(entries) = fs::read_dir(&self.resume_dir) else { return 0 };
        let mut restored = 0;
        for path in entries.filter_map(|e| e.ok().map(|e| e.path())) {
            if path.extension().is_none_or(|x| x != RESUME_EXT) {
                continue;
            }
            match fs::read(&path)
                .map_err(AppError::from)
                .and_then(|b| self.session.add_resume_data(&b, !transfer_allowed).map_err(ffi_err))
            {
                Ok(_) => restored += 1,
                Err(e) => {
                    tracing::warn!(file = %path.display(), error = %e, "断点数据无法恢复");
                    let _ = fs::rename(&path, path.with_extension("corrupt"));
                }
            }
        }
        restored
    }

    fn handle_events(&self, events: Vec<lt::LtEvent>) {
        for e in events {
            match e.kind {
                1 => {
                    if let Err(err) = write_atomic(&self.resume_file(&e.hash), &e.data) {
                        tracing::warn!(hash = %e.hash, error = %err, "保存断点数据失败");
                    }
                }
                2 => {
                    let _ = fs::remove_file(self.resume_file(&e.hash));
                    let mut tags = self.tags.lock().unwrap_or_else(|p| p.into_inner());
                    if tags.remove(&e.hash).is_some() {
                        save_tags(&self.resume_dir, &tags);
                    }
                }
                _ => tracing::debug!(message = %e.message, "下载内核"),
            }
        }
    }

    fn set_tag(&self, hash: &str, tag: &str) {
        let mut tags = self.tags.lock().unwrap_or_else(|p| p.into_inner());
        if tags.get(hash).map(String::as_str) != Some(tag) {
            tags.insert(hash.to_owned(), tag.to_owned());
            save_tags(&self.resume_dir, &tags);
        }
    }

    /// 仅有 v2 hash 的磁力取得元数据后改用 v1 标识：标签随之迁移；
    /// 新标识的断点已写好时删除旧标识的断点，避免删除任务后旧断点在下次启动时复活
    fn migrate_tag(&self, old: &str, new: &str) -> String {
        let mut tags = self.tags.lock().unwrap_or_else(|p| p.into_inner());
        let Some(tag) = tags.remove(old) else { return String::new() };
        tags.insert(new.to_owned(), tag.clone());
        save_tags(&self.resume_dir, &tags);
        drop(tags);
        if self.resume_file(new).exists() {
            let _ = fs::remove_file(self.resume_file(old));
        }
        tag
    }

    fn tag_of(&self, hash: &str) -> String {
        self.tags.lock().unwrap_or_else(|p| p.into_inner()).get(hash).cloned().unwrap_or_default()
    }
}

fn pump_loop(inner: &Inner, stop: &AtomicBool) {
    let mut last_save = Instant::now();
    let mut last_stats: Option<Instant> = None;
    while !stop.load(Ordering::Acquire) {
        if last_stats.is_none_or(|t| t.elapsed() >= STATS_INTERVAL) {
            last_stats = Some(Instant::now());
            let _ = inner.session.post_stats();
        }
        match inner.session.pump(500) {
            Ok(events) => inner.handle_events(events),
            Err(e) => tracing::warn!(error = %e.what(), "读取下载内核事件失败"),
        }
        if last_save.elapsed() >= SAVE_INTERVAL {
            last_save = Instant::now();
            if let Err(e) = inner.session.save_resume(false) {
                tracing::warn!(error = %e.what(), "请求保存断点数据失败");
            }
        }
    }
}

#[async_trait]
impl DownloadEngine for LibtorrentEngine {
    async fn status(&self) -> EngineStatus {
        if self.inner.closed.load(Ordering::Acquire) {
            EngineStatus::Error {
                message: "下载内核已关闭".into(),
            }
        } else {
            EngineStatus::Running { version: self.version.clone() }
        }
    }

    async fn add(&self, source: TorrentSource<'_>, save_path: &Path, tag: &str) -> AppResult<String> {
        enum Owned {
            File(Vec<u8>),
            Magnet(String),
        }
        let source = match source {
            TorrentSource::File(b) => Owned::File(b.to_vec()),
            TorrentSource::Magnet(m) => Owned::Magnet(m.to_owned()),
        };
        let save_path = save_path
            .to_str()
            .ok_or_else(|| AppError::validation("savePath", "保存路径包含无法识别的字符"))?
            .to_owned();
        let tag = tag.to_owned();
        self.call(move |inner| {
            let hash = match &source {
                Owned::File(b) => inner.session.add_torrent_file(b, &save_path),
                Owned::Magnet(m) => inner.session.add_magnet(m, &save_path),
            }
            .map_err(ffi_err)?;
            // 同一种子已由其他任务添加时保留原标签，不改变它的归属
            if inner.tag_of(&hash).is_empty() {
                inner.set_tag(&hash, &tag);
            }
            Ok(hash)
        })
        .await
    }

    async fn probe_begin(&self, source: TorrentSource<'_>, path: &str) -> AppResult<()> {
        let (bytes, magnet) = match source {
            TorrentSource::File(b) => (b.to_vec(), String::new()),
            TorrentSource::Magnet(m) => (Vec::new(), m.to_owned()),
        };
        let path = path.to_owned();
        self.call(move |inner| {
            if crate::online::any_in_use() && crate::online::hash_in_use(&source_hash(&bytes, &magnet).map_err(ffi_err)?) {
                return Err(AppError::conflict_t("onlineBusy", "该种子正在在线播放"));
            }
            inner.session.probe_begin(&bytes, &magnet, &path).map_err(ffi_err)
        })
        .await
    }

    async fn probe_files(&self, path: &str) -> AppResult<Vec<TorrentFile>> {
        let path = path.to_owned();
        self.call(move |inner| inner.session.probe_files(&path).map(torrent_files).map_err(ffi_err))
            .await
    }
    async fn probe_plan(&self, path: &str, skip: Vec<i32>) -> AppResult<()> {
        let path = path.to_owned();
        self.call(move |inner| inner.session.probe_plan(&path, &skip).map_err(ffi_err)).await
    }
    async fn probe_status(&self, path: &str) -> AppResult<Option<super::engine::ProbeProgress>> {
        let path = path.to_owned();
        self.call(move |inner| {
            let s = inner.session.probe_status(&path).map_err(ffi_err)?;
            Ok((!s.hash.is_empty()).then_some(super::engine::ProbeProgress {
                hash: s.hash,
                verified: s.verified,
                total: s.total,
                finished: s.finished,
                failed: s.failed,
            }))
        })
        .await
    }

    async fn probe_hold(&self, path: &str, blocked: bool) -> AppResult<()> {
        let path = path.to_owned();
        self.call(move |inner| inner.session.probe_hold(&path, blocked).map_err(ffi_err)).await
    }

    async fn probe_end(&self, path: &str, action: super::engine::ProbeAction<'_>) -> AppResult<Option<String>> {
        let path = path.to_owned();
        use super::engine::ProbeAction;
        let discard = matches!(action, ProbeAction::Discard);
        let tag = if let ProbeAction::Adopt(tag) = action { Some(tag.to_owned()) } else { None };
        self.call(move |inner| {
            let hash = inner.session.probe_end(&path, tag.is_some(), discard).map_err(ffi_err)?;
            if hash.is_empty() {
                return Ok(None);
            }
            if let Some(tag) = tag {
                inner.set_tag(&hash, &tag);
            }
            Ok(Some(hash))
        })
        .await
    }

    async fn torrents(&self) -> AppResult<Vec<TorrentInfo>> {
        self.call(|inner| {
            let list = inner.session.torrents().map_err(ffi_err)?;
            Ok(list.into_iter().map(|t| to_info(inner, t)).collect())
        })
        .await
    }

    async fn files(&self, hash: &str) -> AppResult<Vec<TorrentFile>> {
        let hash = hash.to_ascii_lowercase();
        self.call(move |inner| {
            let files = inner.session.files(&hash).map_err(ffi_err)?;
            Ok(torrent_files(files))
        })
        .await
    }

    async fn pause(&self, hash: &str) -> AppResult<()> {
        let hash = hash.to_ascii_lowercase();
        self.call(move |inner| inner.session.pause(&hash).map_err(ffi_err)).await
    }

    async fn resume(&self, hash: &str) -> AppResult<()> {
        let hash = hash.to_ascii_lowercase();
        self.call(move |inner| inner.session.resume(&hash).map_err(ffi_err)).await
    }

    async fn set_extra(&self, hash: &str, extra: bool) -> AppResult<()> {
        let hash = hash.to_ascii_lowercase();
        self.call(move |inner| inner.session.set_extra(&hash, extra).map_err(ffi_err)).await
    }

    async fn remove(&self, hash: &str, delete_files: bool) -> AppResult<()> {
        let hash = hash.to_ascii_lowercase();
        self.call(move |inner| {
            inner.session.remove(&hash, delete_files).map_err(ffi_err)?;
            // 断点与标签立即清掉，不等内核的移除事件：删除后马上退出时，旧断点不会在下次启动复活
            let _ = fs::remove_file(inner.resume_file(&hash));
            let mut tags = inner.tags.lock().unwrap_or_else(|p| p.into_inner());
            if tags.remove(&hash).is_some() {
                save_tags(&inner.resume_dir, &tags);
            }
            Ok(())
        })
        .await
    }

    async fn set_skipped_files(&self, hash: &str, skip: &[i32]) -> AppResult<()> {
        let hash = hash.to_ascii_lowercase();
        let skip = skip.to_vec();
        self.call(move |inner| {
            // 先把所有文件恢复为默认优先级，再把要跳过的设为 0：重复调用结果一致
            let files = inner.session.files(&hash).map_err(ffi_err)?;
            let indices: Vec<i32> = files.iter().map(|f| f.index).collect();
            let priorities: Vec<u8> = indices.iter().map(|i| if skip.contains(i) { 0 } else { 4 }).collect();
            inner.session.set_file_priorities(&hash, &indices, &priorities).map_err(ffi_err)
        })
        .await
    }

    async fn net_status(&self) -> Option<NetStatus> {
        let s = self.call(|inner| inner.session.net_status().map_err(ffi_err)).await.ok()?;
        let some = |s: String| (!s.is_empty()).then_some(s);
        Some(NetStatus {
            listen_port: s.listen_port,
            listen_error: some(s.listen_error),
            mapped_port: (s.mapped_port > 0).then_some(s.mapped_port),
            mapping_error: some(s.mapping_error),
            reachable: s.has_incoming,
            port_locked: crate::config::env_listen_port().is_some(),
        })
    }

    async fn apply_settings(&self, settings: &Settings) -> AppResult<()> {
        let s = to_lt_settings(settings);
        self.call(move |inner| inner.session.apply_settings(&s).map_err(ffi_err)).await
    }

    async fn shutdown(&self) {
        if self.inner.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.pump_stop.store(true, Ordering::Release);
        let pump = self.pump.lock().unwrap_or_else(|p| p.into_inner()).take();
        let inner = self.inner.clone();
        let done = tokio::task::spawn_blocking(move || {
            if let Some(handle) = pump {
                let _ = handle.join();
            }
            if let Err(e) = inner.session.pause_session() {
                tracing::warn!(error = %e.what(), "暂停下载内核失败");
            }
            if let Err(e) = inner.session.save_resume(true) {
                tracing::warn!(error = %e.what(), "退出时请求保存断点数据失败");
            }
            let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
            let pending = |inner: &Inner| inner.session.outstanding().unwrap_or(0);
            while pending(&inner) > 0 && Instant::now() < deadline {
                match inner.session.pump(200) {
                    Ok(events) => inner.handle_events(events),
                    Err(_) => break,
                }
            }
            pending(&inner)
        })
        .await;
        match done {
            Ok(0) => tracing::info!("下载内核已保存断点数据并停止"),
            Ok(n) => tracing::warn!(pending = n, "下载内核停止时仍有断点数据未保存"),
            Err(e) => tracing::warn!(error = %e, "下载内核停止失败"),
        }
    }
}

fn to_info(inner: &Inner, t: lt::LtTorrent) -> TorrentInfo {
    let state = if !t.error.is_empty() {
        TorrentState::Error(t.error)
    } else if t.paused {
        TorrentState::Paused
    } else {
        match t.state {
            0 => TorrentState::Checking,
            2 => TorrentState::Finished,
            3 => TorrentState::Seeding,
            _ => TorrentState::Downloading,
        }
    };
    let remaining = (t.total_wanted - t.total_wanted_done).max(0);
    let mut tag = inner.tag_of(&t.hash);
    if tag.is_empty() && !t.hash_v2.is_empty() && t.hash_v2 != t.hash {
        tag = inner.migrate_tag(&t.hash_v2, &t.hash);
    }
    let peers = PeerStats {
        seeds: t.num_seeds,
        peers: t.num_peers,
        swarm_seeds: (t.list_seeds > 0 || !t.tracker.is_empty()).then_some(t.list_seeds.max(0)),
        swarm_peers: (t.list_peers > 0 || !t.tracker.is_empty()).then_some(t.list_peers.max(0)),
        uploaded: t.all_time_upload,
        seeding_secs: t.seeding_secs,
        tracker: if !t.tracker.is_empty() {
            TrackerStatus::Working { url: t.tracker.clone() }
        } else if !t.tracker_error.is_empty() {
            TrackerStatus::Error {
                message: t.tracker_error.clone(),
            }
        } else {
            TrackerStatus::None
        },
    };
    TorrentInfo {
        tag,
        peers,
        finished: t.finished && t.has_metadata,
        hash: t.hash,
        name: t.name,
        state,
        progress: t.progress.clamp(0.0, 1.0),
        total_size: t.total_wanted,
        downloaded: t.total_wanted_done,
        dl_speed: t.download_rate,
        up_speed: t.upload_rate,
        eta: (t.download_rate > 0 && t.has_metadata).then(|| remaining / t.download_rate),
        save_path: t.save_path,
        queued: t.queued,
        managed: t.auto_managed,
    }
}

fn kib_to_rate(kib: u32) -> i32 {
    i32::try_from(u64::from(kib) * 1024).unwrap_or(i32::MAX)
}

pub(super) fn to_lt_settings(settings: &Settings) -> lt::LtSettings {
    let d = &settings.download;
    let active_downloads = i32::try_from(d.max_active_downloads).unwrap_or(3).max(1);
    let mut s = lt::LtSettings {
        download_rate: kib_to_rate(d.max_download_kib),
        upload_rate: kib_to_rate(d.max_upload_kib),
        active_downloads,
        active_seeds: UNLIMITED,
        active_limit: UNLIMITED,
        proxy_type: 0,
        proxy_host: String::new(),
        proxy_port: 0,
        proxy_username: String::new(),
        proxy_password: String::new(),
        proxy_peers: false,
        listen_port: d.effective_listen_port(),
        port_mapping: true,
    };
    apply_proxy(&mut s, &settings.network.proxy_url);
    s
}

/// 代理：socks5 同时代理 tracker 与 peer 连接；http 代理只用于 tracker（peer 连接经 HTTP CONNECT 不可靠）。
fn apply_proxy(s: &mut lt::LtSettings, proxy_url: &str) {
    let Ok(url) = url::Url::parse(proxy_url.trim()) else { return };
    let Some(host) = url.host_str() else { return };
    let auth = !url.username().is_empty();
    let (kind, peers, default_port) = match url.scheme() {
        "socks5" | "socks5h" => (if auth { 3 } else { 2 }, true, 1080),
        "http" => (if auth { 5 } else { 4 }, false, 8080),
        // libtorrent 不支持 HTTPS 代理（未链接 OpenSSL），下载内核直连，其余网络请求仍走代理
        _ => {
            tracing::warn!(scheme = url.scheme(), "下载内核不支持该代理类型，BT 连接将直连");
            return;
        }
    };
    s.proxy_type = kind;
    s.proxy_host = host.trim_matches(['[', ']']).to_owned();
    s.proxy_port = url.port().unwrap_or(default_port);
    s.proxy_username = percent_decode(url.username());
    s.proxy_password = percent_decode(url.password().unwrap_or_default());
    s.proxy_peers = peers;
}

fn percent_decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s).decode_utf8_lossy().into_owned()
}

fn load_tags(dir: &Path) -> HashMap<String, String> {
    fs::read(dir.join(TAGS_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_tags(dir: &Path, tags: &HashMap<String, String>) {
    let result = serde_json::to_vec_pretty(tags)
        .map_err(AppError::from)
        .and_then(|b| write_atomic(&dir.join(TAGS_FILE), &b));
    if let Err(e) = result {
        tracing::warn!(error = %e, "保存任务标签失败");
    }
}

/// 先写临时文件再改名，避免中途断电留下半个文件
fn write_atomic(path: &Path, data: &[u8]) -> AppResult<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    #[cfg(unix)]
    if let Some(parent) = path.parent()
        && let Ok(dir) = fs::File::open(parent)
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_settings_and_proxy() {
        let mut settings = Settings::default();
        settings.download.max_download_kib = 512;
        settings.download.max_active_downloads = 2;
        settings.network.proxy_url = "socks5h://user:p%40s+s@127.0.0.1:7890".into();
        let s = to_lt_settings(&settings);
        assert_eq!(s.download_rate, 512 * 1024);
        assert_eq!(s.upload_rate, 0);
        assert_eq!((s.active_downloads, s.active_seeds, s.active_limit), (2, -1, -1));
        assert_eq!((s.proxy_type, s.proxy_host.as_str(), s.proxy_port), (3, "127.0.0.1", 7890));
        assert_eq!((s.proxy_username.as_str(), s.proxy_password.as_str()), ("user", "p@s+s"));
        assert!(s.proxy_peers);

        settings.network.proxy_url = "http://proxy.lan".into();
        let s = to_lt_settings(&settings);
        assert_eq!((s.proxy_type, s.proxy_port, s.proxy_peers), (4, 8080, false));

        settings.network.proxy_url = "https://proxy.lan".into();
        assert_eq!(to_lt_settings(&settings).proxy_type, 0, "HTTPS 代理不交给内核");

        settings.network.proxy_url = String::new();
        assert_eq!(to_lt_settings(&settings).proxy_type, 0);
    }

    /// 构造单文件种子（bencode），用于本机互传测试
    fn make_torrent(name: &str, data: &[u8], piece_len: usize) -> Vec<u8> {
        use sha1::{Digest, Sha1};
        let mut pieces = Vec::new();
        for chunk in data.chunks(piece_len) {
            pieces.extend_from_slice(&Sha1::digest(chunk));
        }
        let mut t = Vec::new();
        t.extend_from_slice(
            format!(
                "d4:infod6:lengthi{}e4:name{}:{}12:piece lengthi{}e6:pieces{}:",
                data.len(),
                name.len(),
                name,
                piece_len,
                pieces.len()
            )
            .as_bytes(),
        );
        t.extend_from_slice(&pieces);
        t.extend_from_slice(b"ee");
        t
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn probe_is_private_until_adopted_and_survives_restart_as_one_task() {
        use crate::downloader::engine::ProbeAction;
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings::default();
        let resume = dir.path().join("resume");
        let engine = LibtorrentEngine::start(resume.clone(), &settings).unwrap();
        let winner = dir.path().join("aninest-1");
        let loser = dir.path().join("aninest-2");
        let first = winner.to_str().unwrap();
        let second = loser.to_str().unwrap();
        let torrent = make_torrent("episode.mp4", &[7; 65536], 16384);
        let other = make_torrent("alternative.mp4", &[8; 65536], 16384);
        let online_hash = source_hash(&torrent, "").unwrap();
        crate::online::mark_in_use(&online_hash, true);
        let conflict = engine.probe_begin(TorrentSource::File(&torrent), first).await;
        crate::online::mark_in_use(&online_hash, false);
        assert!(conflict.is_err());
        engine.probe_begin(TorrentSource::File(&torrent), first).await.unwrap();
        assert!(engine.probe_begin(TorrentSource::File(&torrent), second).await.is_err());
        engine.probe_begin(TorrentSource::File(&other), second).await.unwrap();
        let hash = engine.probe_status(first).await.unwrap().unwrap().hash;
        assert_eq!(engine.probe_files(first).await.unwrap()[0].path, "episode.mp4");
        engine.probe_plan(first, vec![]).await.unwrap();
        engine.probe_hold(first, false).await.unwrap();
        assert!(engine.torrents().await.unwrap().is_empty());
        engine.inner.session.save_resume(true).unwrap();
        assert_eq!(engine.inner.session.outstanding().unwrap(), 0);
        assert_eq!(engine.probe_end(first, ProbeAction::Adopt("aninest-1")).await.unwrap(), Some(hash.clone()));
        assert!(engine.probe_end(first, ProbeAction::Discard).await.unwrap().is_none());
        assert!(engine.probe_end(second, ProbeAction::Discard).await.unwrap().is_some());
        assert!(engine.probe_begin(TorrentSource::File(&torrent), second).await.is_err());
        assert_eq!(engine.torrents().await.unwrap().len(), 1);
        engine.shutdown().await;
        drop(engine);
        let restored = LibtorrentEngine::start(resume, &settings).unwrap();
        let tasks = restored.torrents().await.unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].hash, hash);
        assert_eq!(tasks[0].tag, "aninest-1");
        restored.shutdown().await;
    }

    /// 两个内核会话在本机互传一个文件：验证做种、下载、进度、文件列表全链路，不依赖外网。
    #[tokio::test(flavor = "multi_thread")]
    async fn transfers_file_between_local_sessions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let seed_dir = dir.path().join("seed");
        let leech_dir = dir.path().join("leech");
        fs::create_dir_all(&seed_dir).expect("mkdir");
        let data: Vec<u8> = (0..(2 * 1024 * 1024 + 123)).map(|i: u32| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        fs::write(seed_dir.join("Episode 01.mkv"), &data).expect("write");
        let torrent = make_torrent("Episode 01.mkv", &data, 32 * 1024);
        let settings = Settings::default();

        let seeder = LibtorrentEngine::start(dir.path().join("rs"), &settings).expect("seeder");
        let leecher = LibtorrentEngine::start(dir.path().join("rl"), &settings).expect("leecher");
        let hash = seeder.add(TorrentSource::File(&torrent), &seed_dir, "seed").await.expect("seed add");
        assert_eq!(
            leecher.add(TorrentSource::File(&torrent), &leech_dir, "aninest-7").await.expect("leech add"),
            hash
        );

        let port = seeder.inner.session.listen_port().expect("port");
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut seeding = false;
        let mut done = false;
        while Instant::now() < deadline {
            if !seeding {
                seeding = seeder.torrents().await.expect("seed list").iter().any(|t| t.state == TorrentState::Seeding);
            }
            if seeding {
                let _ = leecher.inner.session.connect_peer(&hash, "127.0.0.1", port);
            }
            let t = leecher.torrents().await.expect("leech list").remove(0);
            assert!(!matches!(t.state, TorrentState::Error(_)), "下载出错：{:?}", t.state);
            if t.progress >= 1.0 && matches!(t.state, TorrentState::Seeding | TorrentState::Finished) {
                assert_eq!(t.tag, "aninest-7");
                assert_eq!(t.total_size, data.len() as i64);
                done = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(seeding, "做种端应完成校验进入做种");
        assert!(done, "下载端应在超时前完成");
        let files = leecher.files(&hash).await.expect("files");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "Episode 01.mkv");
        assert!((files[0].progress - 1.0).abs() < f64::EPSILON);
        assert_eq!(fs::read(leech_dir.join("Episode 01.mkv")).expect("read"), data);
        // 做种端的累计上传、端口状态与文件优先级
        // 累计上传由内核每秒结算一次
        let mut s = seeder.torrents().await.expect("seed list").remove(0);
        for _ in 0..30 {
            if s.peers.uploaded > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            s = seeder.torrents().await.expect("seed list").remove(0);
        }
        assert!(s.peers.uploaded > 0, "{:?}", s.peers);
        assert!((s.peers.ratio(s.total_size) - s.peers.uploaded as f64 / data.len() as f64).abs() < 1e-9);
        let net = seeder.net_status().await.expect("net");
        assert_eq!(net.listen_port, port);
        assert!(net.listen_error.is_none(), "{net:?}");
        assert!(files[0].wanted);
        // 优先级经磁盘线程确认后才生效，轮询等待
        let wanted_becomes = async |want: bool| {
            for _ in 0..50 {
                if leecher.files(&hash).await.expect("files")[0].wanted == want {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            false
        };
        leecher.set_skipped_files(&hash, &[files[0].index]).await.expect("skip");
        assert!(wanted_becomes(false).await, "应跳过该文件");
        leecher.set_skipped_files(&hash, &[]).await.expect("unskip");
        assert!(wanted_becomes(true).await, "应恢复下载该文件");
        seeder.shutdown().await;
        leecher.shutdown().await;
    }

    /// 应用层全链路：订阅选中的资源 → 入队 → 派发到真实内核（磁力）→ 同步进度 → 完成后整理进媒体库。
    /// 资源由本机另一个会话做种，不依赖外网。
    #[tokio::test(flavor = "multi_thread")]
    async fn pipeline_downloads_magnet_and_organizes_into_library() {
        use crate::database;
        use crate::downloader::service::Downloads;
        use crate::providers::http::Http;

        let dir = tempfile::tempdir().expect("tempdir");
        let seed_dir = dir.path().join("seed");
        fs::create_dir_all(&seed_dir).expect("mkdir");
        let data: Vec<u8> = (0..(1024 * 1024 + 7)).map(|i: u32| (i.wrapping_mul(40_503) >> 7) as u8).collect();
        fs::write(seed_dir.join("[Group] Show - 01 [1080p].mkv"), &data).expect("write");
        let torrent = make_torrent("[Group] Show - 01 [1080p].mkv", &data, 16 * 1024);

        let mut settings = Settings::default();
        settings.storage.download_dir = dir.path().join("downloads");
        settings.storage.library_dir = dir.path().join("library");

        let seeder = LibtorrentEngine::start(dir.path().join("rs"), &settings).expect("seeder");
        let hash = seeder.add(TorrentSource::File(&torrent), &seed_dir, "seed").await.expect("seed add");
        let engine = LibtorrentEngine::start(dir.path().join("rl"), &settings).expect("engine");

        let db = database::connect(&dir.path().join("t.db")).await.expect("db");
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (1, 'Show', '测试番')")
            .execute(&db)
            .await
            .expect("anime");
        sqlx::query("INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, 'k')")
            .execute(&db)
            .await
            .expect("sub");
        sqlx::query(
            "INSERT INTO release (id, subscription_id, guid, title, torrent_url, info_hash, episode, status) VALUES (1, 1, 'g1', 't', ?, ?, 1, 'selected')",
        )
        .bind(format!("magnet:?xt=urn:btih:{hash}"))
        .bind(&hash)
        .execute(&db)
        .await
        .expect("release");

        let downloads = Downloads { db: &db };
        let http = Http::new(&settings.network, db.clone()).expect("http");
        assert_eq!(downloads.enqueue_selected(&settings.storage.download_dir).await.expect("enqueue"), 1);
        assert_eq!(downloads.dispatch(&engine, &http, &[]).await.expect("dispatch"), 1);

        let port = seeder.inner.session.listen_port().expect("port");
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut completed = Vec::new();
        while completed.is_empty() && Instant::now() < deadline {
            let _ = engine.inner.session.connect_peer(&hash, "127.0.0.1", port);
            let torrents = engine.torrents().await.expect("torrents");
            completed = downloads.sync(&torrents).await.expect("sync");
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        assert_eq!(completed, vec![1], "任务应在超时前完成");
        assert_eq!(downloads.unorganized_completed().await.expect("unorganized"), vec![1]);
        assert_eq!(downloads.organize(&engine, &settings, 1).await.expect("organize"), 1);

        let placed = settings.storage.library_dir.join("测试番").join("Season 01").join("测试番 - S01E01.mkv");
        assert_eq!(fs::read(&placed).expect("library file"), data);
        let task = downloads.get(1).await.expect("task");
        assert!(matches!(task.state.as_str(), "seeding" | "completed"), "state = {}", task.state);
        seeder.shutdown().await;
        engine.shutdown().await;
    }

    /// 真实内核：超出同时下载数的任务在自动队列中排队（queued）；额外来源不占名额直接下载，
    /// 回到自动队列时排在最前、接替名额
    #[tokio::test(flavor = "multi_thread")]
    async fn active_download_limit_queues_torrents_and_extra_sources_bypass_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let save = dir.path().join("downloads");
        let mut settings = Settings::default();
        settings.download.max_active_downloads = 1;
        let engine = LibtorrentEngine::start(dir.path().join("torrents"), &settings).expect("start");
        let mut hashes = Vec::new();
        for (i, h) in ["1".repeat(40), "2".repeat(40), "3".repeat(40)].iter().enumerate() {
            let magnet = format!("magnet:?xt=urn:btih:{h}");
            hashes.push(engine.add(TorrentSource::Magnet(&magnet), &save, &format!("aninest-q{i}")).await.expect("add"));
        }
        let wait_for = async |want: &[&str]| {
            let mut last = Vec::new();
            for _ in 0..100 {
                last = engine.torrents().await.expect("torrents");
                let mut active: Vec<&str> = last.iter().filter(|t| !t.queued).map(|t| t.hash.as_str()).collect();
                active.sort_unstable();
                if active == want && last.iter().filter(|t| t.queued).count() == 3 - want.len() {
                    return last;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            panic!("期望在下载的是 {want:?}：{last:?}");
        };
        wait_for(&[&hashes[0]]).await;
        engine.set_extra(&hashes[2], true).await.expect("extra");
        let list = wait_for(&[&hashes[0], &hashes[2]]).await;
        assert!(list.iter().all(|t| t.managed == (t.hash != hashes[2])), "{list:?}");
        assert!(list.iter().all(|t| t.state == TorrentState::Downloading));
        // 回到自动队列：排在最前，接替名额
        engine.set_extra(&hashes[2], false).await.expect("managed");
        wait_for(&[&hashes[2]]).await;
        engine.shutdown().await;
    }

    /// 真实内核：启动会话、添加磁力任务、查询、暂停、退出保存断点、重启恢复、删除。
    /// 不访问网络之外的资源；只验证内核接入，不等待真实下载完成。
    #[tokio::test(flavor = "multi_thread")]
    async fn session_lifecycle_persists_resume_data() {
        let dir = tempfile::tempdir().expect("tempdir");
        let resume = dir.path().join("torrents");
        let save = dir.path().join("downloads");
        let settings = Settings::default();
        // Big Buck Bunny（公开测试用种子）
        let magnet = "magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=Big+Buck+Bunny";

        let engine = LibtorrentEngine::start(resume.clone(), &settings).expect("start");
        assert!(matches!(engine.status().await, EngineStatus::Running { .. }));
        let hash = engine.add(TorrentSource::Magnet(magnet), &save, "aninest-1").await.expect("add");
        assert_eq!(hash, "dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c");
        // 重复添加返回同一个 hash
        assert_eq!(engine.add(TorrentSource::Magnet(magnet), &save, "aninest-1").await.expect("re-add"), hash);
        let list = engine.torrents().await.expect("torrents");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].tag, "aninest-1");
        engine.pause(&hash).await.expect("pause");
        assert!(engine.add(TorrentSource::File(b"not a torrent"), &save, "x").await.is_err());
        engine.shutdown().await;
        assert!(resume.join(format!("{hash}.{RESUME_EXT}")).exists());
        assert!(engine.torrents().await.is_err());

        let engine = LibtorrentEngine::start(resume.clone(), &settings).expect("restart");
        let mut list = Vec::new();
        for _ in 0..50 {
            list = engine.torrents().await.expect("torrents");
            if !list.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(list.len(), 1, "断点数据应恢复任务");
        assert_eq!(list[0].tag, "aninest-1");
        assert_eq!(list[0].state, TorrentState::Paused);
        engine.remove(&hash, true).await.expect("remove");
        for _ in 0..50 {
            if !resume.join(format!("{hash}.{RESUME_EXT}")).exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(!resume.join(format!("{hash}.{RESUME_EXT}")).exists(), "删除任务后应清理断点文件");
        engine.shutdown().await;
    }
}
