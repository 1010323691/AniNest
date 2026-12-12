//! Library comparisons use the final task directory and libtorrent session.
//! Only the normal dispatcher may promote a trial. Cleanup can remove only
//! handles that are still speculative, never a promoted download.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use super::rules::{Speed, Speeds};
use crate::core::{AppResult, host::Host};
use crate::downloader::engine::{ProbeAction, TorrentSource};
use crate::online::stream::{StreamSourceOwned, probe::WINDOW};

const MARKER: &str = ".aninest-library-probe";
const RESERVE: u64 = 512 << 20;
#[derive(Default)]
pub(super) struct Trials(Vec<(i64, String)>);

pub(super) async fn has_space(dir: &Path) -> bool {
    let dir = dir.to_owned();
    tokio::task::spawn_blocking(move || fs4::available_space(dir).is_ok_and(|n| n >= RESERVE))
        .await
        .unwrap_or(false)
}

async fn begin(host: &Host, anime: i64, epoch: u64, id: i64, url: &str, until: Instant, cancel: &CancellationToken) -> AppResult<Option<String>> {
    let source = tokio::select! {
        _=cancel.cancelled()=>return Ok(None),
        result=tokio::time::timeout_at(until.into(),crate::commands::online::load_source_url(host,anime,url))=>{
            let Ok(source)=result else{return Ok(None)};
            source?
        }
    };
    let _effects = host.gate.effects.read().await;
    let dir = host.settings.read().await.storage.download_dir.clone();
    let path = dir.join(format!("aninest-{id}"));
    let Some(save) = path.to_str() else { return Ok(None) };
    if !host.gate.open() || host.gate.epoch() != epoch || cancel.is_cancelled() || Instant::now() >= until {
        return Ok(None);
    }
    // Never attach to an existing directory or share another task's torrent.
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM download_task WHERE release_id=? OR save_path=?)")
        .bind(id)
        .bind(save)
        .fetch_one(&host.db)
        .await?
    {
        return Ok(None);
    }
    if !has_space(&dir).await || !crate::core::policy::save_path_present(&path) {
        return Ok(None);
    }
    tokio::fs::create_dir(&path).await?;
    if let Err(err) = mark(&host.paths.runtime, &path, id).await {
        let _ = tokio::fs::remove_file(receipt(&host.paths.runtime, id)).await;
        let _ = tokio::fs::remove_dir(&path).await;
        return Err(err.into());
    }
    let source = match &source {
        StreamSourceOwned::File(b) => TorrentSource::File(b),
        StreamSourceOwned::Magnet(m) => TorrentSource::Magnet(m),
    };
    if let Err(e) = host.engine.probe_begin(source, save).await {
        unmark(&host.paths.runtime, &path, id).await;
        let _ = tokio::fs::remove_dir(&path).await;
        return Err(e);
    }
    Ok(Some(save.to_owned()))
}

// A crash may leave an unregistered directory. Require both our private
// receipt and a matching nonce in the freshly created task directory.
fn receipt(runtime: &Path, id: i64) -> PathBuf {
    runtime.join(format!("library-probe-{id}"))
}
async fn mark(runtime: &Path, path: &Path, id: i64) -> std::io::Result<()> {
    let nonce = getrandom::u64().map_err(|_| std::io::Error::other("生成测速标识失败"))?.to_string();
    tokio::fs::write(receipt(runtime, id), &nonce).await?;
    tokio::fs::write(path.join(MARKER), &nonce).await
}
async fn unmark(runtime: &Path, path: &Path, id: i64) {
    let _ = tokio::fs::remove_file(path.join(MARKER)).await;
    let _ = tokio::fs::remove_file(receipt(runtime, id)).await;
}

// A selected release can be dispatched into a different directory after
// a settings change. Only protect the actual task or its pending destination.
async fn owns_path(host: &Host, id: i64, path: &Path) -> AppResult<bool> {
    let target = host.settings.read().await.storage.download_dir.join(format!("aninest-{id}"));
    let registered: Vec<String> = sqlx::query_scalar("SELECT save_path FROM download_task WHERE release_id=? OR save_path=? OR save_path LIKE ?")
        .bind(id)
        .bind(path.to_string_lossy().as_ref())
        .bind(format!("%aninest-{id}"))
        .fetch_all(&host.db)
        .await?;
    let selected = sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM release WHERE id=? AND status='selected')")
        .bind(id)
        .fetch_one(&host.db)
        .await?;
    let path = path.to_owned();
    Ok(tokio::task::spawn_blocking(move || {
        // Comparing strings misses case aliases, bind mounts and linked parents.
        // If an existing task cannot be identified safely, keep its files.
        let matches = |other: &Path| path == other || same_file::is_same_file(&path, other).unwrap_or(true);
        if registered.is_empty() {
            // A pending task's directory may not have been created yet.
            selected
                && (path == target
                    || match (path.parent(), target.parent()) {
                        (Some(a), Some(b)) if !target.exists() => same_file::is_same_file(a, b).unwrap_or(true),
                        _ => matches(&target),
                    })
        } else {
            registered.iter().any(|p| matches(Path::new(p)))
        }
    })
    .await
    .unwrap_or(true))
}

// The nonce proves directory ownership only. Before enabling payload requests,
// save the exact relative paths in the private runtime directory.
async fn record_files(runtime: &Path, id: i64, files: &[crate::downloader::engine::TorrentFile], skip: &[i32], hash: &str) -> std::io::Result<()> {
    let file = receipt(runtime, id);
    let nonce = tokio::fs::read_to_string(&file).await?;
    if nonce.parse::<u64>().is_err() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut names = files.iter().filter(|f| !skip.contains(&f.index)).map(|f| f.path.as_str()).collect::<Vec<_>>();
    let parts = format!(".{hash}.parts");
    names.push(&parts);
    tokio::fs::write(file, format!("{nonce}\n{}", serde_json::to_string(&names)?)).await
}

fn remove_recorded(root: &Path, files: &[String]) -> std::io::Result<()> {
    for name in files {
        let rel = Path::new(name);
        if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
            continue;
        }
        let path = root.join(rel);
        // Never follow a replaced subdirectory or a torrent symlink.
        if !path
            .ancestors()
            .skip(1)
            .take_while(|p| *p != root)
            .all(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()))
        {
            continue;
        }
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() => std::fs::remove_file(&path)?,
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        for parent in path.ancestors().skip(1).take_while(|p| *p != root) {
            if std::fs::remove_dir(parent).is_err() {
                break;
            }
        }
    }
    Ok(())
}

pub(super) async fn recover(host: &Host) -> AppResult<()> {
    if !host.gate.open() {
        return Ok(());
    }
    let dir = host.settings.read().await.storage.download_dir.clone();
    let _cleanup = host.download_cleanup_lock.lock().await;
    let runtime = &host.paths.runtime;
    let mut entries = tokio::fs::read_dir(runtime).await?;
    while let Some(entry) = entries.next_entry().await? {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.strip_prefix("library-probe-"))
            .and_then(|s| s.parse::<i64>().ok())
        else {
            continue;
        };
        let path = dir.join(format!("aninest-{id}"));
        if !tokio::fs::symlink_metadata(&path).await.is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(contents) = tokio::fs::read_to_string(entry.path()).await else {
            continue;
        };
        let (token, list) = contents.split_once('\n').unwrap_or((&contents, "[]"));
        if token.parse::<u64>().is_err() || tokio::fs::read_to_string(path.join(MARKER)).await.ok().as_deref() != Some(token) {
            continue;
        }
        let owned = owns_path(host, id, &path).await?;
        if !owned {
            let Ok(files) = serde_json::from_str::<Vec<String>>(list) else { continue };
            let root = path.clone();
            if !matches!(tokio::task::spawn_blocking(move || remove_recorded(&root, &files)).await, Ok(Ok(()))) {
                continue;
            }
        }
        unmark(runtime, &path, id).await;
        if !owned {
            let _ = tokio::fs::remove_dir(&path).await;
        }
    }
    Ok(())
}

async fn measure(host: &Host, id: i64, path: &str, start: Instant, cancel: &CancellationToken) -> Speed {
    let mut planned = false;
    let mut verified = 0;
    let mut last = start;
    loop {
        tokio::select! {
            _=cancel.cancelled()=>return Speed::default(),
            _=tokio::time::sleep(Duration::from_millis(200))=>{}
        }
        let Ok(Some(s)) = host.engine.probe_status(path).await else {
            return Speed::default();
        };
        if s.failed {
            let _ = host.engine.probe_hold(path, true).await;
            return Speed::default();
        }
        if !planned {
            if start.elapsed() >= WINDOW {
                return Speed::default();
            }
            let Ok(files) = host.engine.probe_files(path).await else {
                return Speed::default();
            };
            if files.is_empty() {
                continue;
            }
            let downloads = crate::downloader::service::Downloads { db: &host.db };
            let skip_unneeded = host.settings.read().await.download.skip_unneeded_files;
            let Ok(skip) = downloads.plan_probe(id, &files, skip_unneeded).await else {
                return Speed::default();
            };
            if record_files(&host.paths.runtime, id, &files, &skip, &s.hash).await.is_err()
                || cancel.is_cancelled()
                || !has_space(Path::new(path)).await
                || host.engine.probe_plan(path, skip).await.is_err()
            {
                return Speed::default();
            }
            planned = true;
            continue;
        }
        if s.verified > verified {
            verified = s.verified;
            last = Instant::now();
        }
        let elapsed = start.elapsed();
        if s.finished || elapsed >= WINDOW {
            let rate = (verified as f64 / elapsed.as_secs_f64().max(0.25)) as i64;
            tracing::info!(
                candidate = id,
                verified,
                total = s.total,
                rate,
                elapsed_ms = elapsed.as_millis(),
                "资源库候选测速完成"
            );
            return Speed {
                rate,
                quiet: !s.finished && verified > 0 && last.elapsed() >= Duration::from_secs(5),
            };
        }
    }
}

impl Trials {
    pub(super) async fn batch(&mut self, host: &Host, anime: i64, epoch: u64, batch: &[(i64, String)], cancel: CancellationToken) -> Speeds {
        let start = Instant::now();
        let mut tasks = JoinSet::new();
        for (id, url) in batch.iter().cloned() {
            let host = host.clone();
            let cancel = cancel.clone();
            tasks.spawn(async move {
                let path = match begin(&host, anime, epoch, id, &url, start + WINDOW, &cancel).await {
                    Ok(Some(path)) => path,
                    Ok(None) => return None,
                    Err(error) => {
                        tracing::debug!(id,%error,"跳过资源库测速");
                        return None;
                    }
                };
                let speed = measure(&host, id, &path, start, &cancel).await;
                // Throttle even the last batch until the dispatcher admits it.
                let blocked = cancel.is_cancelled() || speed.rate == 0 || !has_space(Path::new(&path)).await;
                let _ = host.engine.probe_hold(&path, blocked).await;
                Some((id, path, speed))
            });
        }
        let mut speeds = Speeds::new();
        while let Some(result) = tasks.join_next().await {
            if let Ok(Some((id, path, speed))) = result {
                self.0.push((id, path));
                speeds.insert(id, speed);
            }
        }
        speeds
    }

    pub(super) async fn settle(self, host: &Host, sub: i64, epoch: u64, switching: bool) {
        if self.0.is_empty() {
            return;
        }
        // A stall decision happens on the next runner tick after it checks the
        // current task again. A manual pick may already have been dispatched.
        let start = Instant::now();
        let live = || host.gate.open() && host.gate.epoch() == epoch && !host.cancel_token().is_cancelled();
        let selected = loop {
            if !live() {
                break Vec::new();
            }
            let ids = sqlx::query_scalar::<_, i64>("SELECT id FROM release WHERE subscription_id=? AND status='selected'")
                .bind(sub)
                .fetch_all(&host.db)
                .await
                .unwrap_or_default();
            if !switching || self.0.iter().any(|(id, _)| ids.contains(id)) || start.elapsed() >= Duration::from_secs(8) {
                break ids;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        let (winners, others): (Vec<_>, Vec<_>) = self.0.into_iter().partition(|(id, _)| selected.contains(id));
        let mut removed = Vec::new();
        for (id, path) in others.into_iter().chain(winners) {
            if selected.contains(&id) {
                host.download_notify.notify_one();
                while live() && start.elapsed() < Duration::from_secs(30) {
                    if !matches!(host.engine.probe_status(&path).await, Ok(Some(_))) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
            // A selected task may be waiting for disk space or paused. Preserve
            // its data even when the live handle cannot be adopted before exit.
            let _effects = host.gate.effects.read().await;
            let keep = owns_path(host, id, Path::new(&path)).await.unwrap_or(true);
            let action = if keep { ProbeAction::KeepFiles } else { ProbeAction::Discard };
            match host.engine.probe_end(&path, action).await {
                Ok(Some(_)) if !keep => removed.push((id, PathBuf::from(path))),
                Ok(_) => unmark(&host.paths.runtime, Path::new(&path), id).await,
                Err(error) => tracing::warn!(id,%error,"清理测速任务失败"),
            }
        }
        // libtorrent deletes files asynchronously. Only remove empty folders.
        for (id, path) in &removed {
            unmark(&host.paths.runtime, path, *id).await;
        }
        for _ in 0..12 {
            removed.retain(|(_, path)| std::fs::remove_dir(path).is_err() && path.exists());
            if removed.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn changing_ready_directory_invalidates_trials_and_protects_only_the_task_path() {
        let dir = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(dir.path()).await;
        let epoch = host.gate.epoch();
        let mut guard = host.settings.write().await;
        let old = guard.storage.download_dir.join("aninest-1");
        let mut next = guard.clone();
        next.storage.download_dir = dir.path().join("another");
        std::fs::create_dir(&next.storage.download_dir).unwrap();
        let new = next.storage.download_dir.join("aninest-1");
        crate::commands::settings::publish(&host, &mut guard, next, None).await;
        drop(guard);
        assert!(host.gate.open() && host.gate.epoch() != epoch);
        sqlx::raw_sql(
            "INSERT INTO anime(id,name,eps) VALUES(1,'Show',3);
        INSERT INTO subscription(id,anime_id,keyword,status) VALUES(1,1,'Show','active');
        INSERT INTO release(id,subscription_id,guid,title,torrent_url,episode,status) VALUES(1,1,'x','Show','test',1,'selected');",
        )
        .execute(&host.db)
        .await
        .unwrap();
        std::fs::create_dir(&old).unwrap();
        assert!(!owns_path(&host, 1, &old).await.unwrap());
        std::fs::create_dir(&new).unwrap();
        assert!(owns_path(&host, 1, &new).await.unwrap());
        sqlx::query("INSERT INTO download_task(title,torrent_url,tag,save_path,release_id) VALUES('Show','test','test',?,1)")
            .bind(old.to_str())
            .execute(&host.db)
            .await
            .unwrap();
        assert!(owns_path(&host, 1, &old).await.unwrap());
        assert!(!owns_path(&host, 1, &new).await.unwrap());
        #[cfg(unix)]
        {
            let alias = dir.path().join("alias");
            std::os::unix::fs::symlink(old.parent().unwrap(), &alias).unwrap();
            assert!(owns_path(&host, 1, &alias.join("aninest-1")).await.unwrap());
        }
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_ignores_linked_directories_and_parent_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("probe");
        std::fs::create_dir(&root).unwrap();
        let keep = dir.path().join("user.ass");
        std::fs::write(&keep, "keep").unwrap();
        std::os::unix::fs::symlink(dir.path(), root.join("link")).unwrap();
        remove_recorded(&root, &["link/user.ass".into(), "../user.ass".into(), keep.to_string_lossy().into_owned()]).unwrap();
        assert_eq!(std::fs::read_to_string(keep).unwrap(), "keep");
    }

    #[tokio::test]
    async fn recovery_requires_matching_receipt_and_preserves_registered_files() {
        let dir = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(dir.path()).await;
        host.paths.ensure().unwrap();
        let root = host.settings.read().await.storage.download_dir.clone();
        for id in 1..=6 {
            let path = root.join(format!("aninest-{id}"));
            tokio::fs::create_dir(&path).await.unwrap();
            tokio::fs::write(path.join("payload"), b"synthetic").await.unwrap();
            if id != 4 {
                mark(&host.paths.runtime, &path, id).await.unwrap();
                if id != 6 {
                    let file = crate::downloader::engine::TorrentFile::new("payload", 9, 0.);
                    record_files(&host.paths.runtime, id, &[file], &[], "abc").await.unwrap();
                }
                if id == 5 {
                    tokio::fs::write(path.join("user.ass"), b"keep").await.unwrap();
                }
            }
            if id == 3 {
                tokio::fs::write(path.join(MARKER), b"different").await.unwrap();
            }
        }
        sqlx::query("INSERT INTO download_task(title,torrent_url,tag,save_path) VALUES('test','test','test',?)")
            .bind(root.join("aninest-2").to_str().unwrap())
            .execute(&host.db)
            .await
            .unwrap();
        recover(&host).await.unwrap();
        assert!(!root.join("aninest-1").exists());
        assert!(!root.join("aninest-5/payload").exists());
        assert_eq!(std::fs::read(root.join("aninest-5/user.ass")).unwrap(), b"keep");
        assert!(root.join("aninest-6/payload").exists());
        assert!(!root.join("aninest-2").join(MARKER).exists());
        for id in 2..=4 {
            assert_eq!(std::fs::read(root.join(format!("aninest-{id}/payload"))).unwrap(), b"synthetic");
        }
    }
}
