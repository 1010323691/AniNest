//! 日志维护：详细日志（debug / trace）24 小时后自动回到 info；日志目录总大小超过上限时删除最旧的文件。

use std::path::Path;
use std::time::Duration;

use crate::config::{LogLevel, Settings};
use crate::core::host::Host;

/// 详细日志保持时长
pub const VERBOSE_SECS: i64 = 24 * 3600;
/// 日志目录总大小上限
pub const MAX_LOG_BYTES: u64 = 200 * 1024 * 1024;
const TICK: Duration = Duration::from_secs(10 * 60);

/// 维护详细日志开始时间：切到详细级别时记下，切回时清空；返回是否有变化
pub fn track_verbose(prev: &Settings, next: &mut Settings, now: i64) -> bool {
    let (was, is) = (prev.diagnostics.log_level.is_verbose(), next.diagnostics.log_level.is_verbose());
    let since = match (was, is) {
        (_, false) => None,
        (false, true) => Some(now),
        (true, true) => prev.diagnostics.verbose_since.or(Some(now)),
    };
    let changed = next.diagnostics.verbose_since != since;
    next.diagnostics.verbose_since = since;
    changed
}

/// 详细日志已超过保持时长：返回回落后的设置
pub fn expire_verbose(s: &Settings, now: i64) -> Option<Settings> {
    if !s.diagnostics.log_level.is_verbose() {
        return None;
    }
    let since = s.diagnostics.verbose_since?;
    if now - since < VERBOSE_SECS {
        return None;
    }
    let mut next = s.clone();
    next.diagnostics.log_level = LogLevel::Info;
    next.diagnostics.verbose_since = None;
    Some(next)
}

/// 日志目录超过上限时，从最旧的日志文件开始删除（保留最新的一份）；返回删除的文件数
pub fn prune_logs(dir: &Path, max_bytes: u64) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut files: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("aninest"))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            meta.is_file().then(|| (meta.modified().unwrap_or(std::time::UNIX_EPOCH), meta.len(), e.path()))
        })
        .collect();
    files.sort_by_key(|(t, _, _)| *t);
    let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
    let mut removed = 0;
    // 最后一份是正在写入的，不删
    let keep = files.pop();
    for (_, len, path) in files {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
            removed += 1;
        }
    }
    drop(keep);
    removed
}

pub fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

async fn run_once(host: &Host) {
    let expired = expire_verbose(&*host.settings.read().await, now_secs()).is_some();
    if expired {
        let mut guard = host.settings.write().await;
        // 等写锁期间设置可能已被用户改过：按最新设置重新判断
        if let Some(next) = expire_verbose(&guard, now_secs()) {
            match crate::config::save_settings(&host.db, &next).await {
                Ok(()) => {
                    if let Err(e) = host.log.set_level(LogLevel::Info) {
                        tracing::warn!(error = %e, "恢复日志级别失败");
                    }
                    *guard = next;
                    tracing::info!("详细日志已开启 24 小时，自动恢复为 info");
                }
                Err(e) => tracing::warn!(error = %e, "恢复日志级别失败"),
            }
        }
    }
    let dir = host.paths.logs.clone();
    let removed = tokio::task::spawn_blocking(move || prune_logs(&dir, MAX_LOG_BYTES)).await.unwrap_or(0);
    if removed > 0 {
        tracing::info!(removed, "日志目录超过上限，已删除最旧的日志");
    }
}

pub fn spawn(host: Host) {
    Host::spawn(async move {
        loop {
            run_once(&host).await;
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = host.cancel_token().cancelled() => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_and_expires_verbose_level() {
        let prev = Settings::default();
        let mut next = prev.clone();
        next.diagnostics.log_level = LogLevel::Debug;
        assert!(track_verbose(&prev, &mut next, 100));
        assert_eq!(next.diagnostics.verbose_since, Some(100));
        // 详细级别之间切换不重新计时
        let mut again = next.clone();
        again.diagnostics.log_level = LogLevel::Trace;
        assert!(!track_verbose(&next, &mut again, 200));
        assert_eq!(again.diagnostics.verbose_since, Some(100));

        assert!(expire_verbose(&again, 100 + VERBOSE_SECS - 1).is_none());
        let reverted = expire_verbose(&again, 100 + VERBOSE_SECS).expect("expired");
        assert_eq!(reverted.diagnostics.log_level, LogLevel::Info);
        assert_eq!(reverted.diagnostics.verbose_since, None);

        let mut back = again.clone();
        back.diagnostics.log_level = LogLevel::Warn;
        assert!(track_verbose(&again, &mut back, 300));
        assert_eq!(back.diagnostics.verbose_since, None);
    }

    #[test]
    fn prunes_oldest_logs_over_limit() {
        let tmp = tempfile::tempdir().unwrap();
        for (i, name) in ["aninest.2026-01-01.log", "aninest.2026-01-02.log", "aninest.2026-01-03.log"]
            .iter()
            .enumerate()
        {
            let p = tmp.path().join(name);
            std::fs::write(&p, vec![b'x'; 100]).unwrap();
            let t = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000 + i as u64 * 100);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        std::fs::write(tmp.path().join("other.txt"), vec![b'x'; 1000]).unwrap();
        assert_eq!(prune_logs(tmp.path(), 150), 2);
        assert!(tmp.path().join("aninest.2026-01-03.log").exists());
        assert!(tmp.path().join("other.txt").exists());
        assert_eq!(prune_logs(tmp.path(), 150), 0);
    }
}
