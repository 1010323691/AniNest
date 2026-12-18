//! 在线会话：客户端播放租约 → 共享种子 → 所选文件。
//!
//! - 独立的 libtorrent 会话（[`crate::downloader::stream`]），与资源库任务隔离；同一宿主同一 info hash 只加一次，
//!   多个租约共享元数据、传输与已校验缓存，释放一个不影响其他观看者
//! - 加入内核时所有文件不下载，只取元数据；确认文件后只启用所选视频与确定配对的字幕
//! - 读取只交出经内核校验的分片里的字节：头前数据暂缺在预算内等待，超时返回可重试状态；发头后超时中止连接，
//!   不把空洞当零、不把短读当正常结束
//! - 优先级由播放器实际请求的字节位置决定（含容器头尾索引），多个租约的窗口取并集、轮流分配、总数有界
//! - 租约靠心跳续约，超时回收；最后一个使用者离开时停止下载并回收受管缓存

use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use serde::Serialize;
pub mod probe;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::config::Settings;
use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::downloader::stream::{StreamBackend, StreamFile, StreamMeta, StreamSource};
use crate::library::progress::EpisodeKey;
use crate::subscription::service::FoundRelease;

/// 磁力取元数据的上限
pub const METADATA_TIMEOUT: Duration = Duration::from_secs(90);
/// 等数据时没有任何有效分片推进的上限
pub const STALL_TIMEOUT: Duration = Duration::from_secs(60);
/// 租约心跳间隔（界面按这个频率续约）与回收时限
pub const HEARTBEAT: Duration = Duration::from_secs(15);
pub const LEASE_TTL: Duration = Duration::from_secs(90);
/// 宿主默认的在线缓存总量与至少保留的空闲空间
#[cfg(any(not(target_os = "android"), test))]
pub const CACHE_QUOTA: u64 = 20 << 30;
fn quota() -> u64 {
    #[cfg(target_os = "android")]
    {
        crate::android::quota_gib() << 30
    }
    #[cfg(not(target_os = "android"))]
    {
        CACHE_QUOTA
    }
}
pub const MIN_FREE: u64 = 2 << 30;
/// 同时活跃的种子与租约上限
const MAX_TORRENTS: usize = if cfg!(target_os = "android") { 2 } else { 4 };
const MAX_LEASES: usize = if cfg!(target_os = "android") { 2 } else { 12 };
/// 起播需要的文件头与文件尾（MP4 尾置 moov、MKV 尾置 Cues）
const HEAD_BYTES: i64 = 4 << 20;
const TAIL_BYTES: i64 = 4 << 20;
/// 当前读取位置往后优先下载的窗口
const WINDOW_BYTES: i64 = 48 << 20;
pub const STREAM_CHUNK: i64 = 512 << 10;
/// 一个种子同时设置截止时间的分片数上限（避免多次拖动形成无界 deadline）
const MAX_DEADLINE_PIECES: usize = 160;
/// 一次 HTTP 读取等待数据：发头前与发头后的预算
pub const WAIT_BEFORE_HEADERS: Duration = Duration::from_secs(20);
pub const WAIT_IN_BODY: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(150);
/// 标记受管缓存目录的文件：清理只删除带这个标记的目录
const MARKER: &str = ".aninest-stream";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// 取元数据
    Metadata,
    /// 待选文件（合集里有多个可能的文件）
    SelectFile,
    /// 起播缓冲：等文件头尾
    Buffering,
    /// 可播
    Ready,
    /// 所选文件已全部下载并通过校验
    Complete,
    Failed,
    Ended,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileOption {
    pub index: i32,
    pub path: String,
    pub size: i64,
    /// 按文件名推断的集号
    pub episode: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeaseView {
    /// 播放进度的宿主时钟采样值，心跳时重新采样。
    pub host_time_us: i64,
    pub playback_id: String,
    /// 读取凭据：只授权这个租约所选文件的媒体与字幕
    pub token: String,
    pub phase: Phase,
    /// 失败或等待的原因代码（metadataTimeout / noPeers / cacheFull / badTorrent / engine / …）
    pub reason: Option<String>,
    pub message: Option<String>,
    pub anime_id: i64,
    pub episode_key: String,
    pub title: String,
    pub file: Option<FileOption>,
    pub options: Vec<FileOption>,
    /// 当前读取位置起连续已校验的字节数，与文件内已校验的总字节
    pub buffered_ahead: i64,
    pub verified_bytes: i64,
    pub download_rate: i64,
    pub peers: i32,
    pub seeds: i32,
    /// 种子里与所选视频同名的文字字幕（`id` 为 `x<文件序号>`，经 `/api/stream/{id}/{token}/subtitles/{track}` 读取）
    #[cfg(feature = "media")]
    pub subtitles: Vec<crate::web_subtitles::Track>,
}

/// 每条媒体 Range 响应持有自己的读头。旧连接继续吐数据时不能覆盖新拖动的预读窗口。
/// 响应被取消时弱引用自动失效，短暂的索引请求结束后回到仍在读取的连接。
#[derive(Default)]
struct ReadWindows {
    active: Vec<Weak<AtomicI64>>,
    last: i64,
}

impl ReadWindows {
    fn touch(&mut self, reader: &Arc<AtomicI64>, pos: i64) {
        self.active.retain(|r| r.strong_count() > 0);
        if reader.swap(pos, Ordering::Relaxed) < 0 {
            self.active.push(Arc::downgrade(reader));
        }
        self.last = self.cursor();
    }

    fn positions(&self) -> impl Iterator<Item = i64> + '_ {
        self.active.iter().rev().filter_map(Weak::upgrade).map(|r| r.load(Ordering::Relaxed))
    }

    fn cursor(&self) -> i64 {
        self.positions().next().unwrap_or(self.last)
    }
}

struct Lease {
    id: String,
    token: String,
    owner: String,
    anime_id: i64,
    key: EpisodeKey,
    title: String,
    hash: String,
    target_episode: Option<i64>,
    file: Option<i32>,
    admitted: bool,
    options: Vec<FileOption>,
    phase: Phase,
    reason: Option<String>,
    message: Option<String>,
    created: Instant,
    heartbeat: Instant,
    reads: ReadWindows,
    last_progress: Instant,
    verified: i64,
    buffered_ahead: i64,
    cancel: CancellationToken,
}

struct Torrent {
    save_path: PathBuf,
    meta: Option<StreamMeta>,
    files_sig: Vec<i32>,
    deadline_sig: Vec<i32>,
}

#[derive(Default)]
struct State {
    leases: HashMap<String, Lease>,
    torrents: HashMap<String, Torrent>,
    /// (owner, 幂等键) → 租约 ID：同一界面的快速点击、重放请求不留孤儿任务
    idem: HashMap<(String, String), String>,
}

pub struct Manager {
    creating: Mutex<()>,
    probes: probe::Pool,
    state: Mutex<State>,
    backend: Mutex<Option<Arc<dyn StreamBackend>>>,
    cache_dir: PathBuf,
    started: std::sync::atomic::AtomicBool,
    closed: std::sync::atomic::AtomicBool,
    /// 有新数据或状态变化：唤醒等待读取的请求
    changed: tokio::sync::Notify,
}

fn random_hex(bytes: usize) -> AppResult<String> {
    let mut raw = vec![0u8; bytes];
    getrandom_fill(&mut raw).map_err(|_| AppError::Platform("无法生成在线播放凭据".into()))?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(feature = "media")]
fn getrandom_fill(buf: &mut [u8]) -> Result<(), ()> {
    getrandom::fill(buf).map_err(|_| ())
}

#[cfg(not(feature = "media"))]
fn getrandom_fill(_: &mut [u8]) -> Result<(), ()> {
    Err(())
}

impl Manager {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self {
            creating: Mutex::new(()),
            probes: Default::default(),
            state: Mutex::new(State::default()),
            backend: Mutex::new(None),
            cache_dir,
            started: Default::default(),
            closed: Default::default(),
            changed: tokio::sync::Notify::new(),
        }
    }

    async fn backend(&self, settings: &Settings) -> AppResult<Arc<dyn StreamBackend>> {
        let mut guard = self.backend.lock().await;
        #[cfg(target_os = "android")]
        crate::android::check_active()?;
        if self.closed.load(std::sync::atomic::Ordering::Acquire) {
            return Err(expired());
        }
        if let Some(b) = guard.as_ref() {
            return Ok(b.clone());
        }
        let (down, up) = rates(settings, true);
        let s = settings.clone();
        let started = tokio::task::spawn_blocking(move || crate::downloader::stream::start(&s, down, up))
            .await
            .map_err(|e| AppError::Platform(format!("在线播放内核启动失败：{e}")))??;
        let b = started.ok_or_else(|| AppError::conflict_t("onlineEngineMissing", "当前构建未包含下载内核，无法在线播放"))?;
        *guard = Some(b.clone());
        Ok(b)
    }

    async fn call<T: Send + 'static>(&self, settings: &Settings, f: impl FnOnce(&dyn StreamBackend) -> AppResult<T> + Send + 'static) -> AppResult<T> {
        let b = self.backend(settings).await?;
        tokio::task::spawn_blocking(move || f(b.as_ref()))
            .await
            .map_err(|e| AppError::Platform(format!("在线播放内核调用失败：{e}")))?
    }

    // A picker may select an untested candidate while its other samples still
    // reserve the space. Add metadata only. The file is admitted by refresh
    // after release_alternatives, with all other viewers still accounted for.
    async fn initial_estimate(&self, owner: &str, probe: Option<&str>, anime: i64, key: &EpisodeKey, size: u64) -> u64 {
        if size <= quota()
            && let Some(id) = probe
            && self.probes.matches_picker(owner, id, anime, key).await
        {
            0
        } else {
            size
        }
    }

    // Called under creating. Reject foreign directories and roll back empty
    // staging directories on invalid input or engine startup failure.
    async fn add_source(&self, settings: &Settings, source: StreamSourceOwned, estimate: u64) -> AppResult<(String, PathBuf)> {
        tokio::fs::create_dir_all(&self.cache_dir).await?;
        let path = self.cache_dir.join(source_dir(&source));
        // An existing probe already accounts for this file. Recheck the
        // chosen video and its subtitles at lease admission.
        if estimate > quota() || (!self.probes.paths().await.contains(&path) && !self.cache_fits(None, Some((path.clone(), estimate))).await) {
            return Err(AppError::conflict_t("cacheFull", "在线播放缓存空间不足"));
        }
        prepare_cache(&path).await?;
        let save = path.clone();
        let result = self
            .call(settings, move |b| match &source {
                StreamSourceOwned::Magnet(m) => b.add(StreamSource::Magnet(m), &save),
                StreamSourceOwned::File(bytes) => b.add(StreamSource::File(bytes), &save),
            })
            .await;
        if result.is_err() {
            self.cache_fits(None, None).await;
        }
        Ok((result?, path))
    }

    /// 后台维护循环：按需启动一次，随宿主退出停止
    fn ensure_driver(self: &Arc<Self>, host: &Host) {
        if self.started.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return;
        }
        let me = self.clone();
        let host = host.clone();
        Host::spawn(async move {
            let cancel = host.cancel_token().clone();
            let mut last_clean = Instant::now();
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                    _ = cancel.cancelled() => break,
                }
                if me.closed.load(std::sync::atomic::Ordering::Acquire) {
                    break;
                }
                let settings = host.settings.read().await.clone();
                if let Err(e) = me.tick(&host, &settings).await {
                    tracing::debug!(error = %e, "在线会话维护失败");
                }
                if last_clean.elapsed() >= Duration::from_secs(30) {
                    last_clean = Instant::now();
                    let _guard = me.creating.lock().await;
                    me.cache_fits(None, None).await;
                }
            }
        });
    }

    /// 创建在线租约（幂等）：加入种子、只取元数据，后台确认文件后开始起播缓冲
    #[allow(clippy::too_many_arguments)]
    pub async fn create(
        self: &Arc<Self>,
        host: &Host,
        owner: &str,
        idem: &str,
        anime_id: i64,
        key: &EpisodeKey,
        release: &FoundRelease,
        torrent: StreamSourceOwned,
        probe_id: Option<&str>,
    ) -> AppResult<LeaseView> {
        let _guard = self.creating.lock().await;
        if self.closed.load(std::sync::atomic::Ordering::Acquire) {
            return Err(AppError::conflict_t("onlineClosed", "服务正在退出"));
        }
        let settings = host.settings.read().await.clone();
        // 远程取种期间可能已登出，先拒绝这类请求，再在登记租约时原子复核。
        #[cfg(feature = "server")]
        crate::server::check_stream_session().await?;
        {
            let st = self.state.lock().await;
            if let Some(id) = st.idem.get(&(owner.to_owned(), idem.to_owned())) {
                let l = st.leases.get(id).filter(|l| l.owner == owner && l.phase != Phase::Ended).ok_or_else(expired)?;
                return Ok(view_of(l, st.torrents.get(&l.hash)));
            }
            let live = st.leases.values().filter(|l| l.phase != Phase::Ended).count();
            if live >= MAX_LEASES {
                return Err(AppError::conflict_t("onlineBusy", "同时在线播放的会话太多，请先关闭其他播放"));
            }
        }
        // 合集按实际选中的文件计费，未知大小的磁力在拿到元数据后复核。
        let estimate = if release.is_batch || release.ep_to.is_some() {
            0
        } else {
            release.size.unwrap_or(0).max(0) as u64
        };
        self.ensure_driver(host);
        let estimate = self.initial_estimate(owner, probe_id, anime_id, key, estimate).await;
        let (hash, save_path) = self.add_source(&settings, torrent, estimate).await?;
        let mut st = self.state.lock().await;
        if !st.torrents.contains_key(&hash) && st.torrents.len() >= MAX_TORRENTS {
            // Leave a probe intact when admission fails so the user can pick again.
            drop(st);
            if !self.probes.contains(&hash).await {
                let _ = self.call(&settings, move |b| b.remove(&hash, false)).await;
                self.cache_fits(None, None).await;
            }
            return Err(AppError::conflict_t("onlineBusy", "同时在线播放的资源太多，请先关闭其他播放"));
        }
        if self.probes.contains(&hash).await {
            let h = hash.clone();
            self.call(&settings, move |b| b.set_upload_only(&h, false)).await?;
        }
        let handed_off = self.probes.promote(&hash).await;
        let promoted = handed_off.is_some();
        let (save_path, files_sig) = handed_off.unwrap_or((save_path, Vec::new()));
        let now = Instant::now();
        st.torrents.entry(hash.clone()).or_insert_with(|| Torrent {
            save_path,
            meta: None,
            files_sig,
            deadline_sig: Vec::new(),
        });
        // revoke 同样在 state 锁中结束租约。复核之后发生的登出必能看到新租约。
        #[cfg(feature = "server")]
        crate::server::check_stream_session().await?;
        let id = random_hex(12)?;
        let lease = Lease {
            id: id.clone(),
            token: random_hex(16)?,
            owner: owner.to_owned(),
            anime_id,
            key: key.clone(),
            title: release.title.clone(),
            hash: hash.clone(),
            target_episode: key.main_episode(),
            file: None,
            admitted: false,
            options: Vec::new(),
            phase: Phase::Metadata,
            reason: None,
            message: None,
            created: now,
            heartbeat: now,
            reads: ReadWindows::default(),
            last_progress: now,
            verified: 0,
            buffered_ahead: 0,
            cancel: CancellationToken::new(),
        };
        st.leases.insert(id.clone(), lease);
        st.idem.insert((owner.to_owned(), idem.to_owned()), id.clone());
        super::mark_in_use(&hash, true);
        drop(st);
        // Only a successful selection can release the other reservations.
        // Do so before refresh can make its final file admission decision.
        if let Some(probe) = probe_id {
            self.release_alternatives(&settings, owner, probe, anime_id, key, &hash).await;
        }
        drop(_guard);
        if promoted {
            // Use the same admission and verified-piece checks as the driver, without waiting
            // for a maintenance tick followed by another client poll.
            self.refresh(std::slice::from_ref(&hash), Some(&id), &settings).await;
            self.reschedule(&hash, &settings).await;
        }
        tracing::info!(anime_id, episode = %key, %hash, promoted, "在线播放：已加入种子");
        self.view(&id, owner).await
    }

    pub async fn view(&self, id: &str, owner: &str) -> AppResult<LeaseView> {
        let st = self.state.lock().await;
        let l = st.leases.get(id).filter(|l| l.owner == owner).ok_or_else(expired)?;
        Ok(view_of(l, st.torrents.get(&l.hash)))
    }

    /// 心跳：续约，并带上播放器的位置（只用于状态展示与回收，字节窗口以实际请求为准）
    pub async fn heartbeat(&self, id: &str, owner: &str) -> AppResult<LeaseView> {
        {
            let mut st = self.state.lock().await;
            let l = st
                .leases
                .get_mut(id)
                .filter(|l| l.owner == owner && l.phase != Phase::Ended)
                .ok_or_else(expired)?;
            l.heartbeat = Instant::now();
        }
        self.view(id, owner).await
    }

    /// 用户确认合集里要播的文件（只接受服务端下发的选项）
    pub async fn confirm_file(&self, id: &str, owner: &str, index: i32) -> AppResult<LeaseView> {
        {
            let mut st = self.state.lock().await;
            let l = st.leases.get_mut(id).filter(|l| l.owner == owner).ok_or_else(expired)?;
            if l.phase != Phase::SelectFile || !l.options.iter().any(|o| o.index == index) {
                return Err(AppError::validation("fileIndex", "只能从列出的文件中选择"));
            }
            l.file = Some(index);
            l.phase = Phase::Buffering;
            l.heartbeat = Instant::now();
        }
        self.changed.notify_waiters();
        self.view(id, owner).await
    }

    /// 把租约转交给另一个所有者（播放页 → 宿主的 mpv 会话，失败时交回）：只有当前所有者能转交，结束的租约不能转交
    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    pub async fn transfer(&self, id: &str, from: &str, to: &str) -> AppResult<LeaseView> {
        let mut st = self.state.lock().await;
        let l = st
            .leases
            .get_mut(id)
            .filter(|l| l.owner == from && l.phase != Phase::Ended)
            .ok_or_else(expired)?;
        l.owner = to.to_owned();
        l.heartbeat = Instant::now();
        let hash = l.hash.clone();
        let l = &st.leases[id];
        Ok(view_of(l, st.torrents.get(&hash)))
    }

    /// 关闭只释放这个租约，重复调用一致
    pub async fn release(&self, id: &str, owner: &str) -> AppResult<()> {
        let mut st = self.state.lock().await;
        if let Some(l) = st.leases.get_mut(id).filter(|l| l.owner == owner) {
            end(l, "released");
        }
        drop(st);
        self.changed.notify_waiters();
        self.collect_idle().await;
        Ok(())
    }

    /// 撤销一组所有者的租约（登出、改密、切换宿主）；`prefix` 为空时撤销全部
    pub async fn revoke(&self, prefix: &str) -> usize {
        let mut st = self.state.lock().await;
        self.probes.revoke(prefix).await;
        let mut n = 0;
        for l in st.leases.values_mut().filter(|l| l.owner.starts_with(prefix) && l.phase != Phase::Ended) {
            end(l, "revoked");
            n += 1;
        }
        drop(st);
        self.changed.notify_waiters();
        n
    }

    /// 读取请求的鉴权：租约 ID 与读取凭据匹配且未结束
    pub async fn authorize(&self, id: &str, token: &str) -> AppResult<ReadHandle> {
        let st = self.state.lock().await;
        let l = st.leases.get(id).filter(|l| l.phase != Phase::Ended).ok_or_else(expired)?;
        if !crate::core::policy::constant_eq(l.token.as_bytes(), token.as_bytes()) {
            return Err(AppError::NotFound);
        }
        if !l.admitted {
            return Err(not_ready());
        }
        let t = st.torrents.get(&l.hash).ok_or_else(expired)?;
        let (Some(meta), Some(index)) = (t.meta.as_ref(), l.file) else {
            return Err(not_ready());
        };
        let file = meta.files.iter().find(|f| f.index == index).cloned().ok_or(AppError::NotFound)?;
        let path = safe_join(&t.save_path, &file.path).ok_or(AppError::NotFound)?;
        Ok(ReadHandle {
            reader: Arc::new(AtomicI64::new(-1)),
            lease: l.id.clone(),
            hash: l.hash.clone(),
            file,
            meta: meta.clone(),
            path,
            root: t.save_path.clone(),
            cancel: l.cancel.clone(),
        })
    }

    /// 等待文件内 [start, end) 全部校验通过，返回 false 表示超时
    pub async fn wait_range(&self, h: &ReadHandle, start: i64, end: i64, budget: Duration, settings: &Settings) -> AppResult<bool> {
        if let Some(l) = self.state.lock().await.leases.get_mut(&h.lease) {
            l.reads.touch(&h.reader, start);
            l.heartbeat = l.heartbeat.max(Instant::now() - HEARTBEAT);
        }
        self.wait_range_quiet(h, start, end, budget, settings).await
    }

    /// 同 [`Self::wait_range`]，但不移动租约的读取位置（字幕等附属文件）
    pub async fn wait_range_quiet(&self, h: &ReadHandle, start: i64, end: i64, budget: Duration, settings: &Settings) -> AppResult<bool> {
        let Some((first, last)) = h.meta.pieces_for(&h.file, start, end) else {
            return Ok(true);
        };
        let deadline = Instant::now() + budget;
        let mut scheduled = false;
        loop {
            if h.cancel.is_cancelled() {
                return Err(expired());
            }
            let hash = h.hash.clone();
            let have = self.call(settings, move |b| b.have(&hash, first, last)).await?;
            if !have.is_empty() && have.iter().all(|x| *x) {
                return Ok(true);
            }
            if !scheduled {
                // 立即按新位置排一次优先级，不等维护循环
                scheduled = true;
                self.reschedule(&h.hash, settings).await;
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            tokio::select! {
                _ = tokio::time::sleep(POLL) => {}
                _ = self.changed.notified() => {}
                _ = h.cancel.cancelled() => return Err(expired()),
            }
        }
    }

    async fn refresh(&self, hashes: &[String], only: Option<&str>, settings: &Settings) {
        let selected = |l: &Lease| only.is_none_or(|id| l.id == id);
        for hash in hashes {
            let h = hash.clone();
            let meta = match self.call(settings, move |b| b.meta(&h)).await {
                Ok(m) => Some(m),
                Err(e) => {
                    tracing::debug!(%hash, error = %e, "读取在线种子状态失败");
                    None
                }
            };
            let mut st = self.state.lock().await;
            if let (Some(t), Some(m)) = (st.torrents.get_mut(hash), meta) {
                t.meta = Some(m);
            }
            let State { leases, torrents, .. } = &mut *st;
            let Some(t) = torrents.get(hash) else { continue };
            for l in leases.values_mut().filter(|l| selected(l) && &l.hash == hash) {
                advance(l, t);
                fault(l, t);
            }
        }
        // 仅在选中或确认文件时检查一次。串行预留，未获准前不能设置分片优先级。
        let pending: Vec<String> = self
            .state
            .lock()
            .await
            .leases
            .values()
            .filter(|l| selected(l) && l.phase == Phase::Buffering && !l.admitted)
            .map(|l| l.id.clone())
            .collect();
        for id in pending {
            let _guard = self.creating.lock().await;
            let fits = self.cache_fits(Some(&id), None).await;
            let mut st = self.state.lock().await;
            if let Some(l) = st.leases.get_mut(&id).filter(|l| l.phase == Phase::Buffering) {
                if fits {
                    l.admitted = true;
                } else {
                    l.phase = Phase::Failed;
                    l.reason = Some("cacheFull".into());
                }
            }
        }
        // 已选文件的租约：查询已校验范围，更新阶段
        let active: Vec<(String, String, i32, i64)> = {
            let st = self.state.lock().await;
            st.leases
                .values()
                .filter(|l| selected(l) && l.admitted && matches!(l.phase, Phase::Buffering | Phase::Ready))
                .filter_map(|l| l.file.map(|f| (l.id.clone(), l.hash.clone(), f, l.reads.cursor())))
                .collect()
        };
        for (id, hash, index, cursor) in active {
            let Some(meta) = self.state.lock().await.torrents.get(&hash).and_then(|t| t.meta.clone()) else {
                continue;
            };
            let Some(file) = meta.files.iter().find(|f| f.index == index).cloned() else {
                continue;
            };
            let Some((first, last)) = meta.pieces_for(&file, 0, file.size) else {
                continue;
            };
            let h = hash.clone();
            let Ok(have) = self.call(settings, move |b| b.have(&h, first, last)).await else {
                continue;
            };
            let verified: i64 = have
                .iter()
                .enumerate()
                .filter(|(_, x)| **x)
                .map(|(i, _)| {
                    let (a, b) = meta.piece_range_in_file(&file, first + i as i32);
                    b - a
                })
                .sum();
            let piece_of = |pos: i64| ((file.offset + pos) / meta.piece_length) as i32 - first;
            let ready_range = |a: i64, b: i64| -> bool {
                let (a, b) = (a.clamp(0, file.size), b.clamp(0, file.size));
                b <= a || (piece_of(a)..=piece_of(b - 1)).all(|p| have.get(p as usize).copied().unwrap_or(false))
            };
            let mut ahead = 0;
            let mut p = piece_of(cursor.clamp(0, (file.size - 1).max(0)));
            while have.get(p as usize).copied().unwrap_or(false) {
                let (_, b) = meta.piece_range_in_file(&file, first + p);
                ahead = b - cursor;
                p += 1;
            }
            let mut st = self.state.lock().await;
            if let Some(l) = st.leases.get_mut(&id).filter(|l| matches!(l.phase, Phase::Buffering | Phase::Ready)) {
                if verified > l.verified {
                    l.last_progress = Instant::now();
                }
                l.verified = verified;
                l.buffered_ahead = ahead.max(0);
                if verified >= file.size {
                    l.phase = Phase::Complete;
                } else if l.phase == Phase::Buffering && ready_range(0, HEAD_BYTES) && ready_range(file.size - TAIL_BYTES, file.size) {
                    l.phase = Phase::Ready;
                }
                if matches!(l.phase, Phase::Buffering) && l.last_progress.elapsed() > STALL_TIMEOUT && meta.download_rate == 0 {
                    l.reason = Some(if meta.peers == 0 { "noPeers" } else { "stalled" }.into());
                } else if l.reason.as_deref().is_some_and(|r| r == "noPeers" || r == "stalled") {
                    l.reason = None;
                }
            }
        }
    }

    /// 维护：元数据与选文件、阶段、优先级、过期回收、种子移除、速率分配
    async fn tick(&self, host: &Host, settings: &Settings) -> AppResult<()> {
        let hashes: Vec<String> = self.state.lock().await.torrents.keys().cloned().collect();
        self.refresh(&hashes, None, settings).await;
        // 过期回收
        {
            let mut st = self.state.lock().await;
            for l in st.leases.values_mut() {
                if l.phase != Phase::Ended && l.heartbeat.elapsed() > LEASE_TTL {
                    tracing::info!(id = %l.id, "在线播放租约超时，回收");
                    end(l, "expired");
                }
            }
            // 结束超过一会儿的租约从表里删掉（保留短时间供重复关闭、晚到请求得到一致结果）
            let gone: Vec<String> = st
                .leases
                .values()
                .filter(|l| l.phase == Phase::Ended && l.heartbeat.elapsed() > LEASE_TTL * 2)
                .map(|l| l.id.clone())
                .collect();
            for id in gone {
                st.leases.remove(&id);
                st.idem.retain(|_, v| v != &id);
            }
        }
        for hash in &hashes {
            self.reschedule(hash, settings).await;
        }
        self.collect_idle().await;
        // 速率分配：有在线租约时在线内核优先，资源库内核让出带宽
        self.apply_rates(host, settings).await;
        self.changed.notify_waiters();
        Ok(())
    }

    // Serialize removal with add and promotion. Never purge a shared torrent on the
    // first release, or let an old cleanup race a new user of the same save path.
    async fn collect_idle(&self) {
        let _guard = self.creating.lock().await;
        let idle: Vec<String> = {
            let st = self.state.lock().await;
            st.torrents
                .keys()
                .filter(|h| !st.leases.values().any(|l| &l.hash == *h && l.phase != Phase::Ended))
                .cloned()
                .collect()
        };
        if idle.is_empty() {
            return;
        }
        let Some(backend) = self.backend.lock().await.clone() else { return };
        for hash in idle {
            if self.probes.contains(&hash).await {
                continue;
            }
            let b = backend.clone();
            let h = hash.clone();
            if matches!(tokio::task::spawn_blocking(move || b.remove(&h, false)).await, Ok(Ok(()))) {
                self.state.lock().await.torrents.remove(&hash);
            }
        }
        self.cache_fits(None, None).await;
    }

    /// 重算一个种子的文件与分片优先级：活跃租约所选文件的并集；各租约窗口轮流取分片，总数有界
    async fn reschedule(&self, hash: &str, settings: &Settings) {
        let _guard = self.creating.lock().await;
        let (files, pieces) = {
            let st = self.state.lock().await;
            let Some(t) = st.torrents.get(hash) else { return };
            let Some(meta) = t.meta.as_ref().filter(|m| m.has_metadata) else { return };
            let leases: Vec<&Lease> = st
                .leases
                .values()
                .filter(|l| l.hash == hash && l.admitted && l.file.is_some() && matches!(l.phase, Phase::Buffering | Phase::Ready | Phase::Complete))
                .collect();
            let mut files: BTreeSet<i32> = BTreeSet::new();
            let mut queues: Vec<Vec<i32>> = Vec::new();
            for l in &leases {
                let Some(file) = meta.files.iter().find(|f| Some(f.index) == l.file) else {
                    continue;
                };
                // 选中的文件立即启用，起播靠片头片尾的截止时间优先。不能先关后开：
                // 关闭期间收到的残缺分片存在 part 文件里，启用时 libtorrent 导出会报
                // file too short 并暂停整个种子。
                files.insert(file.index);
                files.extend(paired_subtitles(meta, file));
                if l.phase == Phase::Complete {
                    continue;
                }
                let mut q = Vec::new();
                let mut push = |a: i64, b: i64| {
                    if let Some((p0, p1)) = meta.pieces_for(file, a.clamp(0, file.size), b.clamp(0, file.size)) {
                        q.extend(p0..=p1);
                    }
                };
                if l.phase == Phase::Buffering {
                    push(0, HEAD_BYTES);
                    push(file.size - TAIL_BYTES, file.size);
                } else {
                    // 先满足并发音视频读取当前块，再把大窗口留给最新请求。
                    for pos in l.reads.positions().take(8) {
                        push(pos, pos + STREAM_CHUNK);
                    }
                    let cursor = l.reads.cursor();
                    push(cursor, cursor + WINDOW_BYTES);
                }
                queues.push(q);
            }
            // 轮流取各租约的下一个分片：多个观看者公平共享，最后一个客户端不会独占缓冲
            let mut pieces: Vec<i32> = Vec::new();
            let mut idx = vec![0usize; queues.len()];
            while pieces.len() < MAX_DEADLINE_PIECES {
                let mut progressed = false;
                for (qi, q) in queues.iter().enumerate() {
                    while idx[qi] < q.len() {
                        let p = q[idx[qi]];
                        idx[qi] += 1;
                        if !pieces.contains(&p) {
                            pieces.push(p);
                            progressed = true;
                            break;
                        }
                    }
                }
                if !progressed {
                    break;
                }
            }
            (files.into_iter().collect::<Vec<i32>>(), pieces)
        };
        let (files_changed, pieces_changed) = {
            let st = self.state.lock().await;
            let Some(t) = st.torrents.get(hash) else { return };
            (t.files_sig != files, t.deadline_sig != pieces)
        };
        if files_changed {
            let (h, f) = (hash.to_owned(), files.clone());
            match self.call(settings, move |b| b.set_files(&h, &f)).await {
                Ok(()) => {
                    if let Some(t) = self.state.lock().await.torrents.get_mut(hash) {
                        t.files_sig = files;
                    }
                }
                Err(e) => tracing::debug!(%hash, error = %e, "设置在线文件优先级失败"),
            }
        }
        if pieces_changed || files_changed {
            let deadlines: Vec<i32> = (0..pieces.len()).map(|i| 300 + (i as i32) * 60).collect();
            let (h, p) = (hash.to_owned(), pieces.clone());
            match self.call(settings, move |b| b.set_deadlines(&h, &p, &deadlines)).await {
                Ok(()) => {
                    if let Some(t) = self.state.lock().await.torrents.get_mut(hash) {
                        t.deadline_sig = pieces;
                    }
                }
                Err(e) => tracing::debug!(%hash, error = %e, "设置在线分片优先级失败"),
            }
        }
    }

    /// 在线内核与资源库内核共享宿主带宽：有在线租约时在线内核拿限额的大头，资源库内核保底；没有时资源库照常
    async fn apply_rates(&self, host: &Host, settings: &Settings) {
        #[cfg(target_os = "android")]
        {
            // No library session to split bandwidth with. Drop the DHT session after
            // the last viewer and sample have relinquished their files.
            let _guard = self.creating.lock().await;
            if self.state.lock().await.torrents.is_empty()
                && self.probes.paths().await.is_empty()
                && let Some(engine) = self.backend.lock().await.take()
            {
                let _ = tokio::task::spawn_blocking(move || engine.shutdown()).await;
            }
        }
        let active = self.state.lock().await.leases.values().any(|l| l.phase != Phase::Ended) || !self.probes.paths().await.is_empty();
        if let Some(b) = self.backend.lock().await.clone() {
            let (down, up) = rates(settings, active);
            let s = settings.clone();
            let _ = tokio::task::spawn_blocking(move || b.set_rates(&s, down, up)).await;
        }
        let mut library = settings.clone();
        if active {
            let d = &mut library.download;
            if d.max_download_kib > 0 {
                d.max_download_kib = (d.max_download_kib / 4).max(64);
            }
            if d.max_upload_kib > 0 {
                d.max_upload_kib = (d.max_upload_kib / 2).max(16);
            }
        }
        let sig = (library.download.max_download_kib, library.download.max_upload_kib);
        let changed = {
            let mut last = LIBRARY_RATES.lock().unwrap_or_else(|p| p.into_inner());
            let changed = *last != Some(sig);
            *last = Some(sig);
            changed
        };
        if changed && let Err(e) = host.engine.apply_settings(&library).await {
            tracing::debug!(error = %e, "调整资源库内核速率失败");
        }
    }

    /// 回收未使用的受管目录。准入按当前租约和候选文件合计。
    async fn cache_fits(&self, candidate: Option<&str>, incoming: Option<(PathBuf, u64)>) -> bool {
        let st = self.state.lock().await;
        let mut in_use: Vec<PathBuf> = st.torrents.values().map(|t| t.save_path.clone()).collect();
        in_use.extend(self.probes.paths().await);
        let incoming = incoming.filter(|(path, _)| !in_use.contains(path));
        if let Some((path, _)) = &incoming {
            in_use.push(path.clone());
        }
        // 相同种子的多租约共享文件。磁盘已有部分由 dir_size 统计，只预留余量。
        let mut files = self.probes.reservations().await;
        for l in st
            .leases
            .values()
            .filter(|l| matches!(l.phase, Phase::Buffering | Phase::Ready | Phase::Complete) && (l.admitted || candidate == Some(l.id.as_str())))
        {
            let Some(t) = st.torrents.get(&l.hash) else { return false };
            let Some(meta) = &t.meta else { return false };
            let Some(video) = meta.files.iter().find(|f| Some(f.index) == l.file) else {
                return false;
            };
            let subs = paired_subtitles(meta, video);
            for f in meta.files.iter().filter(|f| f.index == video.index || subs.contains(&f.index)) {
                let Some(path) = safe_join(&t.save_path, &f.path) else { return false };
                files.insert(path, f.size.max(0) as u64);
            }
        }
        drop(st);
        let dir = self.cache_dir.clone();
        tokio::task::spawn_blocking(move || {
            let estimate = incoming.map_or(0, |(path, size)| size.saturating_sub(dir_size(&path)));
            let need = files.into_iter().fold(estimate, |sum, (path, size)| {
                let written = std::fs::metadata(path).map(|m| allocated(&m)).unwrap_or(0);
                sum.saturating_add(size.saturating_sub(written))
            });
            clean_dir(&dir, &in_use, need).is_some()
        })
        .await
        .unwrap_or(false)
    }

    #[cfg(target_os = "android")]
    pub async fn clear_idle_cache(&self) -> AppResult<()> {
        let _guard = self.creating.lock().await;
        tokio::fs::create_dir_all(&self.cache_dir).await?;
        if self.cache_fits(None, None).await {
            Ok(())
        } else {
            Err(AppError::conflict_t("cacheFull", "在线播放缓存空间不足"))
        }
    }

    #[cfg(target_os = "android")]
    pub async fn suspend(&self) {
        let _guard = self.creating.lock().await;
        self.revoke("").await;
        self.state.lock().await.torrents.clear();
        if let Some(engine) = self.backend.lock().await.take() {
            let _ = tokio::task::spawn_blocking(move || engine.shutdown()).await;
        }
    }

    /// 宿主停止：关闭准入、撤销全部租约、唤醒等待中的读取，再停止内核
    pub async fn shutdown(&self) {
        let _guard = self.creating.lock().await;
        self.closed.store(true, std::sync::atomic::Ordering::Release);
        self.revoke("").await;
        if let Some(b) = self.backend.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), tokio::task::spawn_blocking(move || b.shutdown())).await;
        }
        purge_abandoned(self.cache_dir.clone()).await;
    }
}

static LIBRARY_RATES: std::sync::Mutex<Option<(u32, u32)>> = std::sync::Mutex::new(None);

/// 在线内核的速率（字节/秒，0 不限）
fn rates(settings: &Settings, active: bool) -> (i32, i32) {
    let d = &settings.download;
    let kib = |k: u32| i32::try_from(u64::from(k) * 1024).unwrap_or(i32::MAX);
    if !active {
        return (kib(d.max_download_kib), kib(d.max_upload_kib));
    }
    let share = |total: u32, keep: u32| if total == 0 { 0 } else { kib(total.saturating_sub(keep).max(total / 2)) };
    (
        share(d.max_download_kib, (d.max_download_kib / 4).max(64)),
        share(d.max_upload_kib, (d.max_upload_kib / 2).max(16)),
    )
}

/// 创建租约时的种子来源（已下载并校验的 .torrent 或磁力）
#[derive(Clone)]
pub enum StreamSourceOwned {
    File(Vec<u8>),
    Magnet(String),
}

/// 每个来源一个缓存目录（按来源内容取名，同一种子重试时复用已下载的数据）
fn source_dir(s: &StreamSourceOwned) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    match s {
        StreamSourceOwned::File(b) => h.update(b),
        StreamSourceOwned::Magnet(m) => {
            // 同一磁力的不同 tracker 参数视为同一来源
            let key = m.split('&').find(|p| p.contains("xt=")).unwrap_or(m);
            h.update(key.as_bytes())
        }
    }
    h.finalize().iter().take(10).map(|b| format!("{b:02x}")).collect()
}

/// 读取请求持有的租约信息
pub struct ReadHandle {
    reader: Arc<AtomicI64>,
    pub lease: String,
    pub hash: String,
    pub file: StreamFile,
    pub meta: StreamMeta,
    pub path: PathBuf,
    /// 种子的缓存根目录
    pub root: PathBuf,
    pub cancel: CancellationToken,
}

fn expired() -> AppError {
    AppError::conflict_t("streamExpired", "在线播放会话已结束，请重新选择资源")
}

fn not_ready() -> AppError {
    AppError::conflict_t("streamNotReady", "还在准备在线播放，请稍候")
}

/// 结束租约（重复调用无副作用）：同时释放对种子的占用，资源库的同一任务不必等租约从表里删除
fn end(l: &mut Lease, reason: &str) {
    if l.phase == Phase::Ended {
        return;
    }
    super::mark_in_use(&l.hash, false);
    l.phase = Phase::Ended;
    l.reason = Some(reason.into());
    l.cancel.cancel();
}

fn view_of(l: &Lease, t: Option<&Torrent>) -> LeaseView {
    let meta = t.and_then(|t| t.meta.as_ref());
    let file = l.file.and_then(|i| l.options.iter().find(|o| o.index == i).cloned()).or_else(|| {
        let f = meta?.files.iter().find(|f| Some(f.index) == l.file)?;
        Some(FileOption {
            index: f.index,
            path: f.path.clone(),
            size: f.size,
            episode: None,
        })
    });
    LeaseView {
        host_time_us: crate::library::progress::host_seq(),
        playback_id: l.id.clone(),
        token: l.token.clone(),
        phase: l.phase,
        reason: l.reason.clone(),
        message: l.message.clone(),
        anime_id: l.anime_id,
        episode_key: l.key.to_string(),
        title: l.title.clone(),
        file,
        options: l.options.clone(),
        buffered_ahead: l.buffered_ahead,
        verified_bytes: l.verified,
        download_rate: meta.map_or(0, |m| m.download_rate),
        peers: meta.map_or(0, |m| m.peers),
        seeds: meta.map_or(0, |m| m.seeds),
        #[cfg(feature = "media")]
        subtitles: meta.zip(l.file).map_or_else(Vec::new, |(m, i)| stream_subtitles(m, i)),
    }
}

#[cfg(feature = "media")]
fn stream_subtitles(meta: &StreamMeta, index: i32) -> Vec<crate::web_subtitles::Track> {
    let Some(video) = meta.files.iter().find(|f| f.index == index) else {
        return Vec::new();
    };
    paired_subtitles(meta, video)
        .into_iter()
        .filter_map(|i| {
            let sub = meta.files.iter().find(|f| f.index == i)?;
            crate::web_subtitles::sibling_track(format!("x{i}"), Path::new(&video.path), Path::new(&sub.path))
        })
        .collect()
}

/// 读取所选视频配对的一条外挂字幕：只接受与视频同名的文字字幕，等它整体校验完成
#[cfg(feature = "media")]
pub async fn read_subtitle(manager: &Manager, h: &ReadHandle, track: &str, settings: &Settings) -> AppResult<(String, crate::web_subtitles::Format)> {
    let index: i32 = track.strip_prefix('x').and_then(|n| n.parse().ok()).ok_or(AppError::NotFound)?;
    if !paired_subtitles(&h.meta, &h.file).contains(&index) {
        return Err(AppError::NotFound);
    }
    let sub = h.meta.files.iter().find(|f| f.index == index).cloned().ok_or(AppError::NotFound)?;
    let sub_handle = ReadHandle {
        reader: Arc::new(AtomicI64::new(-1)),
        lease: h.lease.clone(),
        hash: h.hash.clone(),
        file: sub.clone(),
        meta: h.meta.clone(),
        path: h.path.clone(),
        root: h.root.clone(),
        cancel: h.cancel.clone(),
    };
    if !manager.wait_range_quiet(&sub_handle, 0, sub.size, WAIT_BEFORE_HEADERS, settings).await? {
        return Err(not_ready());
    }
    let path = safe_join(&h.root, &sub.path).ok_or(AppError::NotFound)?;
    let raw = tokio::fs::read(&path).await?;
    Ok(crate::web_subtitles::convert_external(Path::new(&sub.path), &raw))
}

/// libtorrent pauses a torrent on a storage error and stops all peers. Without
/// this the lease would wait forever as an apparently empty swarm.
fn fault(l: &mut Lease, t: &Torrent) {
    if !matches!(l.phase, Phase::Buffering | Phase::Ready) {
        return;
    }
    let Some(e) = t.meta.as_ref().and_then(|m| m.error.as_ref()) else { return };
    tracing::warn!(id = %l.id, hash = %l.hash, error = %e, "在线种子出错，结束租约");
    l.phase = Phase::Failed;
    l.reason = Some("badTorrent".into());
    l.message = Some(e.clone());
}

/// 元数据到达后确认文件；超时、坏种按原因失败
fn advance(l: &mut Lease, t: &Torrent) {
    if l.phase != Phase::Metadata {
        return;
    }
    let Some(meta) = t.meta.as_ref() else { return };
    if let Some(e) = &meta.error {
        l.phase = Phase::Failed;
        l.reason = Some("badTorrent".into());
        l.message = Some(e.clone());
        return;
    }
    if !meta.has_metadata {
        if l.created.elapsed() > METADATA_TIMEOUT {
            l.phase = Phase::Failed;
            l.reason = Some(if meta.peers == 0 { "metadataNoPeers" } else { "metadataTimeout" }.into());
        }
        return;
    }
    let (choice, options) = choose_file(meta, l.target_episode);
    l.options = options;
    match choice {
        Some(index) => {
            l.file = Some(index);
            l.phase = Phase::Buffering;
            l.last_progress = Instant::now();
        }
        None if l.options.is_empty() => {
            l.phase = Phase::Failed;
            l.reason = Some("noVideo".into());
        }
        None => l.phase = Phase::SelectFile,
    }
}

/// 按文件表确定要播的视频：只有一个正片视频时直接选；合集里按文件名集号唯一匹配目标集时选；
/// 否则列出候选文件（文件名、大小、推断集号）等用户确认，不按文件顺序猜
pub fn choose_file(meta: &StreamMeta, target: Option<i64>) -> (Option<i32>, Vec<FileOption>) {
    let videos: Vec<&StreamFile> = meta
        .files
        .iter()
        .filter(|f| !f.pad && crate::library::fsutil::is_video(Path::new(&f.path)) && safe_relative(&f.path))
        .collect();
    let main: Vec<&StreamFile> = videos
        .iter()
        .copied()
        .filter(|f| !crate::downloader::service::is_extra_video(&f.path))
        .collect();
    let options: Vec<FileOption> = main
        .iter()
        .map(|f| {
            let name = Path::new(&f.path).file_name().and_then(|n| n.to_str()).unwrap_or(&f.path);
            FileOption {
                index: f.index,
                path: f.path.clone(),
                size: f.size,
                episode: crate::providers::release_parser::parse_title(name).episode.map(i64::from),
            }
        })
        .collect();
    if options.len() == 1 {
        return (Some(options[0].index), options);
    }
    if let Some(n) = target {
        let hits: Vec<&FileOption> = options.iter().filter(|o| o.episode == Some(n)).collect();
        if hits.len() == 1 {
            return (Some(hits[0].index), options);
        }
    }
    (None, options)
}

/// 只配对同目录、同主名的字幕，允许 .zh-Hans 等语言后缀。不要把 10 或 1.5 集当作第 1 集。
fn paired_subtitles(meta: &StreamMeta, video: &StreamFile) -> Vec<i32> {
    let Some((stem, _)) = video.path.rsplit_once('.') else { return Vec::new() };
    meta.files
        .iter()
        .filter(|f| {
            let Some(tail) = f.path.strip_prefix(stem).and_then(|s| s.strip_prefix('.')) else {
                return false;
            };
            !f.pad
                && f.size < (32 << 20)
                && !tail.contains(['/', '\\'])
                && !tail.starts_with(|c: char| c.is_ascii_digit())
                && crate::library::fsutil::is_subtitle(Path::new(&f.path))
        })
        .map(|f| f.index)
        .collect()
}

/// 种子里的相对路径不能跳出缓存目录
fn safe_relative(p: &str) -> bool {
    let path = Path::new(p);
    !path.is_absolute() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    safe_relative(rel).then(|| base.join(rel))
}

// A dedicated, marked child directory is the only unit we ever delete. Do not
// adopt existing foreign directories or follow a link in place of a marker.
fn managed(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir()) && path.join(MARKER).symlink_metadata().is_ok_and(|m| m.is_file())
}

// libtorrent tears a removed torrent down asynchronously. A late block write or
// part-file flush can recreate its directory after the sweep, without the
// marker. Only names produced by source_dir qualify, so foreign data is safe.
fn orphaned(path: &Path) -> bool {
    let ours = |n: &str| n.len() == 20 && n.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    path.file_name().and_then(|n| n.to_str()).is_some_and(ours) && path.symlink_metadata().is_ok_and(|m| m.is_dir()) && !managed(path)
}

async fn prepare_cache(path: &Path) -> AppResult<()> {
    // Never adopt a stale part file. Its header maps pieces that were not written.
    if orphaned(path) {
        tokio::fs::remove_dir_all(path).await?;
    }
    match tokio::fs::create_dir(path).await {
        Ok(()) => tokio::fs::write(path.join(MARKER), b"").await?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && managed(path) => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

/// Only called before the first job or after closing admission and stopping the engine.
pub(crate) async fn purge_abandoned(dir: PathBuf) {
    let _ = tokio::task::spawn_blocking(move || clean_dir(&dir, &[], 0)).await;
}

fn clean_dir(dir: &Path, in_use: &[PathBuf], need: u64) -> Option<usize> {
    if !dir.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let mut removed = 0;
    let mut total = 0u64;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if !managed(&path) && !orphaned(&path) {
            continue;
        }
        if !in_use.contains(&path) {
            match std::fs::remove_dir_all(&path) {
                Ok(()) => {
                    removed += 1;
                    continue;
                }
                Err(e) => {
                    // A reader may still hold a file on Windows. Preserve ownership
                    // if the marker was removed before the failed unlink.
                    if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                        let _ = std::fs::File::create_new(path.join(MARKER));
                    }
                    tracing::debug!(path = %path.display(), error = %e, "回收在线缓存失败，稍后重试");
                }
            }
        }
        total = total.saturating_add(dir_size(&path));
    }
    (total.saturating_add(need) <= quota() && fs4::available_space(dir).unwrap_or(0) >= MIN_FREE.saturating_add(need)).then_some(removed)
}

fn dir_size(p: &Path) -> u64 {
    let mut n = 0;
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                if let Ok(m) = e.metadata() {
                    if m.is_dir() {
                        stack.push(e.path());
                    } else {
                        // 稀疏文件按实际占用估计（只读到已写入的部分）；拿不到时按逻辑大小
                        n += allocated(&m);
                    }
                }
            }
        }
    }
    n
}

#[cfg(unix)]
fn allocated(m: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    m.blocks() * 512
}

#[cfg(not(unix))]
fn allocated(m: &std::fs::Metadata) -> u64 {
    m.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn meta(files: &[(&str, i64)]) -> StreamMeta {
        let mut offset = 0;
        let files = files
            .iter()
            .enumerate()
            .map(|(i, (p, s))| {
                let f = StreamFile {
                    index: i as i32,
                    path: (*p).into(),
                    size: *s,
                    offset,
                    pad: false,
                    wanted: false,
                };
                offset += s;
                f
            })
            .collect();
        StreamMeta {
            has_metadata: true,
            has_web_seeds: false,
            name: "t".into(),
            piece_length: 1 << 20,
            num_pieces: ((offset + (1 << 20) - 1) >> 20) as i32,
            last_piece_size: offset - (((offset + (1 << 20) - 1) >> 20) - 1) * (1 << 20),
            files,
            payload: 0,
            download_rate: 0,
            upload_rate: 0,
            peers: 0,
            seeds: 0,
            error: None,
            save_path: String::new(),
        }
    }

    #[test]
    fn old_range_cannot_steal_seek_window() {
        let mut reads = ReadWindows::default();
        let old = Arc::new(AtomicI64::new(-1));
        let seek = Arc::new(AtomicI64::new(-1));
        reads.touch(&old, 0);
        reads.touch(&seek, 90 << 20);
        reads.touch(&old, 1 << 20);
        assert_eq!(reads.positions().collect::<Vec<_>>(), [90 << 20, 1 << 20]);
        assert_eq!(reads.cursor(), 90 << 20);
        let index = Arc::new(AtomicI64::new(-1));
        reads.touch(&index, 200 << 20);
        drop(index);
        assert_eq!(reads.cursor(), 90 << 20);
        drop(old);
        reads.touch(&seek, 91 << 20);
        drop(seek);
        assert_eq!(reads.cursor(), 91 << 20);
    }

    #[test]
    fn torrent_error_after_metadata_fails_the_lease() {
        let now = Instant::now();
        let mut l = Lease {
            id: "l".into(),
            token: String::new(),
            owner: "o".into(),
            anime_id: 1,
            key: crate::library::progress::EpisodeKey::parse("ep:2").unwrap(),
            title: String::new(),
            hash: "h".into(),
            target_episode: Some(2),
            file: Some(0),
            admitted: true,
            options: Vec::new(),
            phase: Phase::Buffering,
            reason: None,
            message: None,
            created: now,
            heartbeat: now,
            reads: ReadWindows::default(),
            last_progress: now,
            verified: 0,
            buffered_ahead: 0,
            cancel: CancellationToken::new(),
        };
        let mut t = Torrent {
            save_path: PathBuf::new(),
            meta: Some(meta(&[("a.mkv", 5 << 20)])),
            files_sig: Vec::new(),
            deadline_sig: Vec::new(),
        };
        fault(&mut l, &t);
        assert_eq!((l.phase, l.reason.as_deref()), (Phase::Buffering, None), "healthy torrent keeps buffering");
        t.meta.as_mut().unwrap().error = Some("file too short".into());
        fault(&mut l, &t);
        assert_eq!(
            (l.phase, l.reason.as_deref(), l.message.as_deref()),
            (Phase::Failed, Some("badTorrent"), Some("file too short"))
        );
    }

    #[test]
    fn subtitles_match_only_the_selected_episode_in_its_directory() {
        let m = meta(&[
            ("P/Show - 1.mkv", 5 << 20),
            ("P/Show - 10.mkv", 5 << 20),
            ("P/Show - 1.5.mkv", 5 << 20),
            ("P/Show - 1.ass", 10),
            ("P/Show - 1.zh-Hans.srt", 10),
            ("P/Show - 10.ass", 10),
            ("P/Show - 1.5.sc.ass", 10),
            ("P/Show - 1.extra/sub.ass", 10),
            ("P/Show - 1.extra\\sub.ass", 10),
        ]);
        assert_eq!(paired_subtitles(&m, &m.files[0]), vec![3, 4]);
        assert_eq!(paired_subtitles(&m, &m.files[1]), vec![5]);
        assert_eq!(paired_subtitles(&m, &m.files[2]), vec![6]);
    }

    #[test]
    fn picks_the_only_video_or_the_unique_episode_match() {
        let m = meta(&[
            ("Show/[G] Show - 01 [1080p].mkv", 100 << 20),
            ("Show/NCOP.mkv", 10 << 20),
            ("Show/[G] Show - 01 [1080p].ass", 1 << 20),
        ]);
        let (pick, opts) = choose_file(&m, Some(1));
        assert_eq!(pick, Some(0));
        assert_eq!(opts.len(), 1, "NCOP 等附带视频不列入");
        assert_eq!(paired_subtitles(&m, &m.files[0]), vec![2]);
        let pack = meta(&[
            ("P/[G] Show - 01.mkv", 5 << 20),
            ("P/[G] Show - 02.mkv", 5 << 20),
            ("P/[G] Show - 03.mkv", 5 << 20),
        ]);
        assert_eq!(choose_file(&pack, Some(2)).0, Some(1));
        let (none, opts) = choose_file(&pack, Some(14));
        assert_eq!(none, None, "合集里找不到目标集时不按文件顺序猜");
        assert_eq!(opts.len(), 3);
    }

    #[test]
    fn rejects_paths_escaping_the_cache() {
        assert!(safe_relative("a/b.mkv"));
        assert!(!safe_relative("../b.mkv"));
        assert!(!safe_relative("/etc/passwd"));
        assert!(safe_join(Path::new("/c"), "a/../../x").is_none());
    }

    #[test]
    fn piece_math_covers_file_boundaries() {
        let m = meta(&[("a.mkv", (1 << 20) + 10), ("b.mkv", 3 << 20)]);
        let b = &m.files[1];
        // b 从第 0 片的末尾 10 字节之后开始：头部分片与 a 共用
        assert_eq!(m.pieces_for(b, 0, 1), Some((1, 1)));
        assert_eq!(m.pieces_for(b, 0, (1 << 20) - 10 + 1), Some((1, 2)));
        assert_eq!(m.piece_range_in_file(b, 1), (0, (1 << 20) - 10));
        let last = m.num_pieces - 1;
        let (s, e) = m.piece_range_in_file(b, last);
        assert_eq!(e, b.size);
        assert!(s < e);
    }

    #[test]
    fn rates_give_online_the_larger_share_without_pausing_unlimited() {
        let mut s = Settings::default();
        assert_eq!(rates(&s, true), (0, 0), "不限速的零值不是暂停");
        s.download.max_download_kib = 1000;
        let (down, _) = rates(&s, true);
        assert_eq!(down, 750 * 1024);
    }

    #[test]
    fn cache_cleanup_only_touches_marked_cold_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let marked = tmp.path().join("a");
        let foreign = tmp.path().join("b");
        std::fs::create_dir_all(&marked).unwrap();
        std::fs::create_dir_all(&foreign).unwrap();
        std::fs::write(marked.join(MARKER), b"").unwrap();
        std::fs::write(marked.join("x.mkv"), vec![0u8; 1024]).unwrap();
        std::fs::write(foreign.join("y.mkv"), vec![0u8; 1024]).unwrap();
        assert!(clean_dir(tmp.path(), std::slice::from_ref(&marked), CACHE_QUOTA).is_none());
        assert!(marked.exists());
        assert_eq!(clean_dir(tmp.path(), &[], 0), Some(1));
        assert!(!marked.exists() && foreign.exists());
        assert_eq!(clean_dir(tmp.path(), &[], 0), Some(0));
    }

    #[tokio::test]
    async fn recovery_rejects_unowned_paths_and_only_purges_stream_data() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        let foreign = tmp.path().join("foreign");
        std::fs::create_dir(&foreign).unwrap();
        assert!(prepare_cache(&foreign).await.is_err());
        prepare_cache(&cache).await.unwrap();
        prepare_cache(&cache).await.unwrap();
        std::fs::write(cache.join("sample.parts"), b"test").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(cache.join(MARKER), foreign.join(MARKER)).unwrap();
        assert!(!managed(&foreign));
        purge_abandoned(tmp.path().to_owned()).await;
        assert!(!cache.exists() && foreign.exists());
        // A removed torrent flushed its part file after the sweep.
        let late = tmp.path().join(source_dir(&StreamSourceOwned::Magnet("magnet:?xt=urn:btih:late".into())));
        for reuse in [true, false] {
            std::fs::create_dir(&late).unwrap();
            std::fs::write(late.join(".late.parts"), b"stale").unwrap();
            if reuse {
                prepare_cache(&late).await.unwrap();
                assert!(managed(&late) && !late.join(".late.parts").exists());
            }
            purge_abandoned(tmp.path().to_owned()).await;
            assert!(!late.exists() && foreign.exists());
        }
    }
}
