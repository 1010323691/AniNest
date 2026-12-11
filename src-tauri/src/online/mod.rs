//! 在线追番：剧集播放目录、候选资源查询，以及边下边播的在线会话（见 design/online-follow.plan.md）。
//!
//! - [`catalog`]：番剧级播放目录与剧集键，正式库优先判定
//! - [`candidates`]：未订阅也能用的逐集资源查询与归并
//! - [`stream`]：独立 BT 内核上的在线租约、文件与分片调度、已校验区间读取

pub mod candidates;
pub mod catalog;
pub mod stream;

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

tokio::task_local! {
    /// 发起命令的登录会话（服务端版按会话 Cookie 区分）：在线租约归属于「登录会话 + 客户端实例」，
    /// 登出只撤销该会话的租约；桌面本地版为 `local`
    pub static OWNER_SCOPE: String;
}

pub fn owner_scope() -> String {
    OWNER_SCOPE.try_with(Clone::clone).unwrap_or_else(|_| "local".into())
}

/// 由登录会话令牌派生的归属标识（不保存令牌本身）
#[cfg(feature = "server")]
pub fn scope_of_session(token: Option<&str>) -> String {
    use sha2::{Digest, Sha256};
    match token {
        Some(t) => {
            let d = Sha256::digest(t.as_bytes());
            format!("s{}", d.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>())
        }
        None => "open".into(),
    }
}

/// 新建在线会话的入口：切回资源库模式后关闭，已开始的播放保留到正常离开或租约到期
static ADMISSION: AtomicBool = AtomicBool::new(true);
/// 在线会话正在使用的种子（规范化 info hash → 引用数）：资源库不在会话退出前把同一种子派发为活跃任务
static IN_USE: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

pub fn close_admission() {
    ADMISSION.store(false, Ordering::Release);
}

pub fn open_admission() {
    ADMISSION.store(true, Ordering::Release);
}

pub fn admission_open() -> bool {
    ADMISSION.load(Ordering::Acquire)
}

pub fn hash_in_use(hash: &str) -> bool {
    let key = hash.to_ascii_lowercase();
    IN_USE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .is_some_and(|m| m.get(&key).is_some_and(|n| *n > 0))
}

pub(crate) fn mark_in_use(hash: &str, used: bool) {
    let key = hash.to_ascii_lowercase();
    let mut guard = IN_USE.lock().unwrap_or_else(|p| p.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if used {
        *map.entry(key).or_default() += 1;
    } else if let Some(n) = map.get_mut(&key) {
        *n = n.saturating_sub(1);
        if *n == 0 {
            map.remove(&key);
        }
    }
}
