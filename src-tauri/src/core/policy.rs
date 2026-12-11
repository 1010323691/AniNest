//! 自动下载闸门：业务模式与保存位置是否就绪，决定宿主能不能新建、派发和整理资源库下载。
//!
//! | 状态 | 自动下载 |
//! | --- | --- |
//! | 资源库模式，目录就绪 | 按原规则 |
//! | 资源库模式，目录待配置或不可用 | 关闭入队、派发与整理，已派发的未完成任务暂停（策略暂停），恢复后自动继续 |
//! | 在线追番模式 | 同上，另外不自动选版、洗版与换源；只因播放下载当前集的临时数据 |
//!
//! 判定统一在后端完成，三端界面只展示结果（见 `get_watch_status`）。

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use serde::Serialize;

use crate::config::{Settings, WatchMode};

/// 保存位置不可用的原因（界面按代码显示文案与设置入口）
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "code")]
pub enum StorageIssue {
    /// 新安装尚未保存或确认下载 / 媒体库目录
    Unconfirmed,
    /// 目录不存在或无法写入
    Unavailable { field: &'static str, path: String, detail: String },
    /// 部署约定的媒体根目录（`ANINEST_MEDIA_DIR`）没有挂载：写进去的只是容器里的占位目录
    NotMounted { path: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageStatus {
    pub ready: bool,
    pub issues: Vec<StorageIssue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GateState {
    /// 资源库模式且目录就绪：按原规则自动下载
    Open,
    /// 在线追番模式
    Online,
    /// 资源库模式，但保存位置待配置或不可用
    StorageNotReady,
}

impl GateState {
    fn to_u8(self) -> u8 {
        match self {
            Self::Open => 0,
            Self::Online => 1,
            Self::StorageNotReady => 2,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Open,
            1 => Self::Online,
            _ => Self::StorageNotReady,
        }
    }
}

/// 宿主的闸门状态。`epoch` 在每次状态变化时递增：长操作开始前记下，写入前复核没有变化
pub struct Gate {
    /// 设置切换持写锁，资源库副作用持读锁。先于设置锁和下载清理锁获取。
    pub(crate) effects: tokio::sync::RwLock<()>,
    // 刷新已持 refresh_lock，不能再排队等 effects（手动选集按相反顺序持锁）。
    // 写方先独占 effects 再独占此锁，故等待 effects 的写方不会挡住正在进行的刷新。
    refresh_effects: tokio::sync::RwLock<()>,
    state: AtomicU8,
    epoch: AtomicU64,
    storage: Mutex<StorageStatus>,
    /// 由关到开的转换待下载循环处理（补做推迟的重新解析、整理并刷新订阅）。
    /// 设置保存、状态查询都可能先观察到这次转换，所以记成标记，而不是让循环自己比较前后状态
    reopened: std::sync::atomic::AtomicBool,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            state: AtomicU8::new(GateState::StorageNotReady.to_u8()),
            effects: Default::default(),
            refresh_effects: Default::default(),
            epoch: AtomicU64::new(0),
            storage: Mutex::new(StorageStatus {
                ready: false,
                issues: Vec::new(),
            }),
            reopened: Default::default(),
        }
    }
}

impl Gate {
    pub fn new(settings: &Settings) -> Self {
        let gate = Self::default();
        gate.update(settings, check_storage(settings));
        // 启动时的初次判定不算重新打开：启动流程自己做整理与首轮刷新
        gate.take_reopened();
        gate
    }

    pub(crate) async fn begin_change(&self) -> (tokio::sync::RwLockWriteGuard<'_, ()>, tokio::sync::RwLockWriteGuard<'_, ()>) {
        let effects = self.effects.write().await;
        (effects, self.refresh_effects.write().await)
    }

    pub(crate) async fn library_refresh(&self, epoch: u64, mode: WatchMode) -> Option<tokio::sync::RwLockReadGuard<'_, ()>> {
        if mode != WatchMode::Library {
            return None;
        }
        let guard = self.refresh_effects.read().await;
        (self.open() && self.epoch() == epoch).then_some(guard)
    }

    /// 取走「闸门重新打开」标记（只有一个消费者：下载循环）
    pub fn take_reopened(&self) -> bool {
        self.reopened.swap(false, Ordering::AcqRel)
    }

    pub fn state(&self) -> GateState {
        GateState::from_u8(self.state.load(Ordering::Acquire))
    }

    /// 能否自动新建、派发、整理资源库下载
    pub fn open(&self) -> bool {
        self.state() == GateState::Open
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    pub fn storage(&self) -> StorageStatus {
        self.storage.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// 按设置与刚检查的目录状态更新，返回 (旧状态, 新状态)
    pub fn update(&self, settings: &Settings, storage: StorageStatus) -> (GateState, GateState) {
        let next = decide(settings.general.watch_mode, storage.ready);
        *self.storage.lock().unwrap_or_else(|p| p.into_inner()) = storage;
        let prev = GateState::from_u8(self.state.swap(next.to_u8(), Ordering::AcqRel));
        if prev != next {
            self.epoch.fetch_add(1, Ordering::AcqRel);
            tracing::info!(?prev, ?next, "自动下载闸门状态变化");
            if next == GateState::Open {
                self.reopened.store(true, Ordering::Release);
            }
        }
        (prev, next)
    }

    /// 立即关闭（切换开始时先关入口，持久化与引擎同步完成后再按结果更新）
    pub fn close_for_switch(&self, next: GateState) {
        if next != GateState::Open {
            let prev = self.state.swap(next.to_u8(), Ordering::AcqRel);
            if prev != next.to_u8() {
                self.epoch.fetch_add(1, Ordering::AcqRel);
            }
        }
    }
}

/// 超过这么多集的番，自动下载前必须确认下载范围（与界面的 `RANGE_REQUIRED_OVER` 一致）
pub const RANGE_REQUIRED_OVER: i64 = 25;

/// 下载范围未确认的订阅能否自动下载：已明确为短番才可以
pub fn range_allows_auto(range_confirmed: bool, eps: Option<i64>) -> bool {
    range_confirmed || eps.is_some_and(|n| n > 0 && n <= RANGE_REQUIRED_OVER)
}

/// 下载专属的手动操作（立即下载、重试、继续、手选入队、换组）在在线追番模式下由后端拒绝
pub fn require_library_mode(settings: &Settings) -> crate::core::AppResult<()> {
    if settings.general.watch_mode == WatchMode::Online {
        return Err(crate::core::AppError::conflict_t(
            "onlineModeDownload",
            "在线追番模式下不新建资源库下载：如需下载入库，请到设置切回资源库模式",
        ));
    }
    Ok(())
}

/// 比较凭据时不因提前返回泄露匹配长度
pub fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn decide(mode: WatchMode, storage_ready: bool) -> GateState {
    match (mode, storage_ready) {
        (WatchMode::Online, _) => GateState::Online,
        (WatchMode::Library, true) => GateState::Open,
        (WatchMode::Library, false) => GateState::StorageNotReady,
    }
}

/// 检查下载与媒体库目录（会访问文件系统，网络盘上可能较慢，异步代码里用 `spawn_blocking` 调用）
pub fn check_storage(settings: &Settings) -> StorageStatus {
    let s = &settings.storage;
    let mut issues = Vec::new();
    if !s.dirs_confirmed {
        issues.push(StorageIssue::Unconfirmed);
    } else {
        if let Some(root) = media_root()
            && (s.download_dir.starts_with(&root) || s.library_dir.starts_with(&root))
            && !is_mount_point(&root)
        {
            issues.push(StorageIssue::NotMounted {
                path: root.display().to_string(),
            });
        }
        if issues.is_empty() {
            for (field, dir) in [("storage.libraryDir", &s.library_dir), ("storage.downloadDir", &s.download_dir)] {
                if let Err(detail) = probe_writable(dir) {
                    issues.push(StorageIssue::Unavailable {
                        field,
                        path: dir.display().to_string(),
                        detail,
                    });
                }
            }
        }
    }
    StorageStatus {
        ready: issues.is_empty(),
        issues,
    }
}

/// 已派发任务登记的保存目录是否仍然可用（换了保存位置后旧任务按原路径验证，不自动改指新目录）
pub fn save_path_available(save_path: &Path) -> bool {
    save_path_present(save_path) && save_path.parent().is_some_and(|p| probe_writable(p).is_ok())
}

/// 下载循环每轮用的轻量检查：只看挂载与目录是否还在，不写盘（不让 NAS 硬盘无法休眠）。
/// 写入探测在初始化、保存设置、手动校验和恢复前做
pub fn save_path_present(save_path: &Path) -> bool {
    let Some(parent) = save_path.parent() else { return false };
    if let Some(root) = media_root()
        && save_path.starts_with(&root)
        && !is_mount_point(&root)
    {
        return false;
    }
    parent.is_dir()
}

/// 容器里部署约定的媒体根目录（镜像默认 `ANINEST_MEDIA_DIR=/data`）。环境变量本身不能证明已挂载：
/// 只有在容器里才要求它是挂载点；直接在系统上运行的服务端版按普通目录检查
fn media_root() -> Option<PathBuf> {
    let in_container = Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists();
    if !in_container {
        return None;
    }
    std::env::var_os("ANINEST_MEDIA_DIR").filter(|d| !d.is_empty()).map(PathBuf::from)
}

/// 目录是挂载点（与上级目录不在同一设备上）。只在类 Unix 系统上判断，其他系统视为已挂载
fn is_mount_point(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = std::fs::metadata(dir) else { return false };
        let parent = dir.parent().unwrap_or(Path::new("/"));
        match std::fs::metadata(parent) {
            // 根目录本身视为挂载点
            Ok(p) => p.dev() != meta.dev() || dir == Path::new("/"),
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        dir.is_dir()
    }
}

/// 不创建目录：目录不存在说明盘掉线或还没配置，自动下载不能替用户把文件写到别处
fn probe_writable(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err("目录不存在".into());
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let probe = dir.join(format!(".aninest-ready-{}-{nanos}", std::process::id()));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .and_then(|f| {
            drop(f);
            std::fs::remove_file(&probe)
        })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refresh_waits_for_writers_and_rechecks_policy() {
        use tokio::time::{Duration, timeout};
        let gate = Gate::default();
        let ready = StorageStatus { ready: true, issues: vec![] };
        gate.update(&Settings::default(), ready.clone());
        let epoch = gate.epoch();
        for switched in [false, true] {
            let writer = gate.begin_change().await;
            let refresh = gate.library_refresh(epoch, WatchMode::Library);
            tokio::pin!(refresh);
            assert!(timeout(Duration::from_millis(10), &mut refresh).await.is_err());
            if switched {
                gate.close_for_switch(GateState::Online);
                gate.update(&Settings::default(), ready.clone());
            }
            drop(writer);
            assert_eq!(timeout(Duration::from_secs(1), refresh).await.unwrap().is_some(), !switched);
        }
    }

    #[tokio::test]
    async fn queued_writer_cannot_block_refresh_behind_manual_selection() {
        use tokio::time::{Duration, timeout};
        let gate = Gate::default();
        gate.update(&Settings::default(), StorageStatus { ready: true, issues: vec![] });
        let _manual = gate.effects.read().await;
        let writer = gate.begin_change();
        tokio::pin!(writer);
        assert!(timeout(Duration::from_millis(10), &mut writer).await.is_err());
        assert!(
            timeout(Duration::from_secs(1), gate.library_refresh(gate.epoch(), WatchMode::Library))
                .await
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn unconfirmed_ranges_only_allow_known_short_shows() {
        assert!(range_allows_auto(true, None));
        assert!(range_allows_auto(false, Some(12)));
        assert!(!range_allows_auto(false, Some(26)));
        assert!(!range_allows_auto(false, None), "总集数未知的在线新增番待确认");
    }

    #[test]
    fn online_mode_always_closes_the_gate() {
        assert_eq!(decide(WatchMode::Online, true), GateState::Online);
        assert_eq!(decide(WatchMode::Online, false), GateState::Online);
        assert_eq!(decide(WatchMode::Library, true), GateState::Open);
        assert_eq!(decide(WatchMode::Library, false), GateState::StorageNotReady);
    }

    #[test]
    fn unconfirmed_dirs_are_not_ready_and_missing_dirs_are_not_created() {
        let tmp = tempfile::tempdir().expect("tmp");
        let mut s = Settings::default();
        s.storage.download_dir = tmp.path().join("dl");
        s.storage.library_dir = tmp.path().join("lib");
        let st = check_storage(&s);
        assert_eq!(st.issues, vec![StorageIssue::Unconfirmed]);
        s.storage.dirs_confirmed = true;
        let st = check_storage(&s);
        assert!(!st.ready);
        assert!(!s.storage.download_dir.exists(), "检查不能替用户创建目录");
        std::fs::create_dir_all(&s.storage.download_dir).unwrap();
        std::fs::create_dir_all(&s.storage.library_dir).unwrap();
        assert!(check_storage(&s).ready);
    }

    #[test]
    fn reopen_is_flagged_even_when_someone_else_observes_the_transition() {
        let mut s = Settings::default();
        s.general.watch_mode = WatchMode::Online;
        let gate = Gate::new(&s);
        assert!(!gate.take_reopened(), "启动时的初次判定不算重新打开");
        s.general.watch_mode = WatchMode::Library;
        let ready = StorageStatus {
            ready: true,
            issues: Vec::new(),
        };
        // 设置保存先观察到这次转换，下载循环之后再查看时前后状态已相同
        gate.update(&s, ready.clone());
        gate.update(&s, ready);
        assert!(gate.take_reopened());
        assert!(!gate.take_reopened(), "只处理一次");
    }

    #[test]
    fn epoch_changes_only_on_transitions() {
        let tmp = tempfile::tempdir().expect("tmp");
        let mut s = Settings::default();
        s.storage.download_dir = tmp.path().join("dl");
        s.storage.library_dir = tmp.path().join("lib");
        s.storage.dirs_confirmed = true;
        std::fs::create_dir_all(&s.storage.download_dir).unwrap();
        std::fs::create_dir_all(&s.storage.library_dir).unwrap();
        let gate = Gate::new(&s);
        assert!(gate.open());
        let e = gate.epoch();
        gate.update(&s, check_storage(&s));
        assert_eq!(gate.epoch(), e);
        s.general.watch_mode = WatchMode::Online;
        gate.update(&s, check_storage(&s));
        assert_eq!(gate.state(), GateState::Online);
        assert!(gate.epoch() > e);
    }

    #[test]
    fn save_path_of_a_vanished_disk_is_unavailable() {
        let tmp = tempfile::tempdir().expect("tmp");
        assert!(save_path_available(&tmp.path().join("aninest-1")));
        assert!(!save_path_available(&tmp.path().join("gone").join("aninest-1")));
    }
}
