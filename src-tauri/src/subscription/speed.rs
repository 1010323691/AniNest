//! Non-blocking speed comparisons for library subscriptions. No network or
//! torrent I/O runs under the subscription lock, writer transaction or gate.
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::rules::{Candidate, Speed, Speeds};
use super::service::{RELEASE_COLUMNS, ReleaseView, SubscriptionService, candidate};
use super::transfer::Trials;
use crate::core::{AppResult, host::Host};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    New,
    Upgrade(i64),
    Switch(i64, bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Request {
    sub: i64,
    epoch: u64,
    episode: i64,
    kind: Kind,
    batch: bool,
    ids: Vec<i64>,
}

struct Sample {
    at: Instant,
    epoch: u64,
    kind: Kind,
    speed: Speed,
}

#[derive(Default)]
struct State {
    waiting: VecDeque<Request>,
    running: Option<Request>,
    testing: Vec<i64>,
    samples: HashMap<(i64, i64), Sample>,
}

#[derive(Default)]
pub struct Queue {
    state: Mutex<State>,
    wake: Notify,
    bad_ready: AtomicBool,
    worker: tokio::sync::Mutex<()>,
}

const FRESH: Duration = Duration::from_secs(10 * 60);
const SWITCH_FRESH: Duration = Duration::from_secs(45);

impl Queue {
    pub async fn drain(&self) {
        drop(self.worker.lock().await);
    }

    pub fn take_bad_ready(&self) -> bool {
        self.bad_ready.swap(false, Ordering::AcqRel)
    }

    pub(super) fn annotate(&self, sub: i64, epoch: u64, rows: &mut [ReleaseView]) {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        for row in rows {
            let includes = |r: &Request| r.sub == sub && r.epoch == epoch && r.ids.binary_search(&row.id).is_ok();
            if state.running.as_ref().is_some_and(includes) && state.testing.contains(&row.id) {
                row.probe_state = Some("testing");
            } else if state.running.as_ref().is_some_and(includes) || state.waiting.iter().any(includes) {
                row.probe_state = Some("pending");
            } else if let Some(s) = state.samples.get(&(sub, row.id)).filter(|s| s.epoch == epoch && s.at.elapsed() < FRESH) {
                row.probe_state = Some(if s.speed.rate <= 0 {
                    "timeout"
                } else if s.speed.quiet {
                    "quiet"
                } else {
                    "measured"
                });
                row.probe_rate = Some(s.speed.rate);
            }
        }
    }

    pub fn request(&self, sub: i64, epoch: u64, kind: Kind, eligible: &[&Candidate]) -> Option<Speeds> {
        let Some(first) = eligible.first() else { return Some(Speeds::new()) };
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let recent = |id| {
            state
                .samples
                .get(&(sub, id))
                .filter(|s| {
                    s.epoch == epoch
                        && match kind {
                            Kind::Switch(..) => s.kind == kind && s.at.elapsed() < SWITCH_FRESH,
                            _ => s.at.elapsed() < FRESH,
                        }
                })
                .map(|s| s.speed)
        };
        let mut speeds = Speeds::new();
        for c in eligible {
            if let Some(s) = recent(c.id) {
                speeds.insert(c.id, s);
            }
        }
        if speeds.len() == eligible.len() {
            if let Kind::Upgrade(current) = kind
                && let Some(s) = recent(current)
            {
                speeds.insert(current, s);
            }
            return Some(speeds);
        }
        // A lone single-episode release has no competitor. Let the real
        // download start immediately. A bundle could block all its singles.
        if kind == Kind::New && eligible.len() == 1 && !first.is_batch {
            return Some(Speeds::new());
        }
        let mut ids: Vec<_> = eligible.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        let req = Request {
            sub,
            epoch,
            episode: i64::from(first.episode?),
            kind,
            batch: first.is_batch,
            ids,
        };
        if state.running.as_ref() != Some(&req) && !state.waiting.contains(&req) {
            if matches!(kind, Kind::Switch(..)) {
                state.waiting.push_front(req);
            } else {
                state.waiting.push_back(req);
            }
            self.wake.notify_one();
        }
        None
    }

    fn take(&self) -> Option<Request> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.running = s.waiting.pop_front();
        s.running.clone()
    }

    fn finish(&self, req: &Request, speeds: Option<Speeds>) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.running = None;
        s.testing.clear();
        s.samples.retain(|_, sample| sample.epoch == req.epoch && sample.at.elapsed() < FRESH);
        if let Some(speeds) = speeds {
            if matches!(req.kind, Kind::Switch(_, true)) {
                self.bad_ready.store(true, Ordering::Release);
            }
            for (id, speed) in speeds {
                s.samples.insert(
                    (req.sub, id),
                    Sample {
                        at: Instant::now(),
                        epoch: req.epoch,
                        kind: req.kind,
                        speed,
                    },
                );
            }
        }
    }
}

async fn current(host: &Host, req: &Request) -> bool {
    if !host.gate.open() || host.gate.epoch() != req.epoch || host.cancel_token().is_cancelled() {
        return false;
    }
    let active = sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM subscription WHERE id=? AND status='active' AND draft=0)")
        .bind(req.sub)
        .fetch_one(&host.db)
        .await
        .unwrap_or(false);
    if !active {
        return false;
    }
    match req.kind {
        Kind::New if req.batch => true,
        Kind::New => !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM release WHERE subscription_id=? AND status='selected' AND ? BETWEEN episode AND COALESCE(ep_to,episode))",
        )
        .bind(req.sub)
        .bind(req.episode)
        .fetch_one(&host.db)
        .await
        .unwrap_or(true),
        Kind::Upgrade(id) | Kind::Switch(id, _) => sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM release WHERE subscription_id=? AND id=? AND status='selected' AND (locked=0 OR ?) AND episode_pending=0)",
        )
        .bind(req.sub)
        .bind(id)
        .bind(matches!(req.kind, Kind::Switch(_, true)))
        .fetch_one(&host.db)
        .await
        .unwrap_or(false),
    }
}

#[derive(PartialEq)]
struct Eligible {
    anime: i64,
    sources: Vec<(i64, String)>,
    skipped: Vec<(i64, i64)>,
    skip_unneeded: bool,
}
async fn eligible_sources(host: &Host, req: &Request) -> AppResult<Option<Eligible>> {
    let svc = SubscriptionService::live(host);
    let sub = svc.get(req.sub).await?;
    let settings = host.settings.read().await.clone();
    if !settings.subscription.speed_selection || !current(host, req).await || !svc.range_allows_auto(req.sub).await? {
        return Ok(None);
    }
    // Read URLs just before testing, never trust a stale list from the UI.
    if !req.batch && sub.skipped_ranges().into_iter().any(|(a, b)| (a..=b).contains(&req.episode)) {
        return Ok(None);
    }
    let prefs = svc.prefs(&sub, &settings).await?;
    #[derive(sqlx::FromRow)]
    struct Source {
        #[sqlx(flatten)]
        release: ReleaseView,
        torrent_url: String,
    }
    let rows: Vec<Source> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {RELEASE_COLUMNS}, torrent_url FROM release r WHERE subscription_id=? AND (episode=? OR is_batch=1) AND trusted=1 AND status='available' AND episode_pending=0
          AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.info_hash=r.info_hash OR t.torrent_url=r.torrent_url)"
    )))
    .bind(req.sub)
    .bind(req.episode)
    .fetch_all(&host.db)
    .await?;
    let eligible = if req.batch {
        let selected: Vec<ReleaseView> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {RELEASE_COLUMNS} FROM release WHERE subscription_id=? AND episode_pending=0 AND status='selected'"
        )))
        .bind(req.sub)
        .fetch_all(&host.db)
        .await?;
        let have = sqlx::query_as("SELECT DISTINCT episode FROM media_file WHERE anime_id=? AND missing=0 AND episode IS NOT NULL")
            .bind(sub.anime_id)
            .fetch_all(&host.db)
            .await?;
        let chosen = super::service::chosen_ranges(&sub, &selected, &have);
        let packs = rows.iter().map(|r| candidate(&r.release)).collect::<Vec<_>>();
        let ids = super::rules::eligible_batches(&prefs, &packs, &chosen)
            .into_iter()
            .map(|c| c.id)
            .collect::<Vec<_>>();
        if !req.ids.iter().any(|id| ids.contains(id)) {
            return Ok(None);
        }
        ids
    } else {
        req.ids.clone()
    };
    let mut sources: Vec<_> = rows
        .into_iter()
        .filter(|r| eligible.contains(&r.release.id) && req.ids.binary_search(&r.release.id).is_ok())
        .filter_map(|r| {
            let c = candidate(&r.release);
            super::rules::acceptable(&prefs, &c).then_some((c.id, r.torrent_url))
        })
        .collect();
    sources.sort_unstable();
    Ok(Some(Eligible {
        anime: sub.anime_id,
        sources,
        skipped: sub.skipped_ranges(),
        skip_unneeded: settings.download.skip_unneeded_files,
    }))
}

async fn compare(host: &Host, req: &Request, trials: &mut Trials) -> AppResult<Option<Speeds>> {
    let Some(initial) = eligible_sources(host, req).await? else { return Ok(None) };
    let sources = &initial.sources;
    let settings = host.settings.read().await.clone();
    let mut speeds: Speeds = req.ids.iter().map(|id| (*id, Speed::default())).collect();
    let limit = settings.general.probe_concurrency as usize;
    let cap = if limit == 0 { sources.len().max(1) } else { limit };
    for batch in sources.chunks(cap) {
        if eligible_sources(host, req).await?.as_ref() != Some(&initial) {
            return Ok(None);
        }
        host.library_probes.state.lock().unwrap_or_else(|e| e.into_inner()).testing = batch.iter().map(|(id, _)| *id).collect();
        host.emit(crate::scheduler::EVENT_SUBSCRIPTIONS_CHANGED);
        let cancel = CancellationToken::new();
        let task = trials.batch(host, initial.anime, req.epoch, batch, cancel.clone());
        tokio::pin!(task);
        // Always join after cancellation so native handles and samples are released.
        loop {
            tokio::select! {
                results=&mut task => { speeds.extend(results); break; }
                _=host.cancel_token().cancelled()=> {cancel.cancel();task.await;return Ok(None);}
                _=tokio::time::sleep(Duration::from_secs(1))=> {
                    if eligible_sources(host,req).await.ok().flatten().as_ref()!=Some(&initial)
                        || !super::transfer::has_space(&settings.storage.download_dir).await {
                        cancel.cancel();task.await;return Ok(None);
                    }
                }
            }
        }
    }
    tracing::info!(subscription=req.sub, episode=req.episode, kind=?req.kind, tested=sources.len(), responding=speeds.values().filter(|s|s.rate>0).count(), "资源库测速完成");
    Ok(Some(speeds))
}

async fn reconsider(host: &Host, req: &Request) -> AppResult<()> {
    if matches!(req.kind, Kind::Switch(..)) {
        // The runner checks real progress, pause state and the active race
        // again before replacing anything.
        host.download_notify.notify_one();
        return Ok(());
    }
    let effects = host.gate.effects.read().await;
    let guard = host.refresh_lock.lock().await;
    if !current(host, req).await {
        return Ok(());
    }
    let svc = SubscriptionService::live(host);
    let sub = svc.get(req.sub).await?;
    let settings = host.settings.read().await.clone();
    let (selected, replaced) = match req.kind {
        Kind::New => (svc.select_missing(&sub, &settings, (!req.batch).then_some(req.episode)).await?, Vec::new()),
        Kind::Upgrade(id) if settings.subscription.auto_upgrade => svc.upgrade_selected(&sub, &settings, Some(id)).await?,
        _ => return Ok(()),
    };
    drop(guard);
    drop(effects);
    crate::scheduler::drop_replaced(host, &replaced).await;
    if selected > 0 || !replaced.is_empty() {
        host.download_notify.notify_one();
    }
    Ok(())
}

pub fn spawn(host: Host) {
    Host::spawn(async move {
        let queue = &host.library_probes;
        let mut recovered = None;
        while !host.cancel_token().is_cancelled() {
            let epoch = host.gate.epoch();
            if host.gate.open() && recovered != Some(epoch) {
                let _guard = queue.worker.lock().await;
                if let Err(error) = super::transfer::recover(&host).await {
                    tracing::warn!(%error,"清理中断的资源库测速失败");
                }
                recovered = Some(epoch);
            }
            let Some(req) = queue.take() else {
                tokio::select! {_=host.cancel_token().cancelled()=>break,_=queue.wake.notified()=>continue}
            };
            let _worker = queue.worker.lock().await;
            if host.cancel_token().is_cancelled() {
                break;
            }
            let mut trials = Trials::default();
            match compare(&host, &req, &mut trials).await {
                Ok(results) => {
                    let retry = results.is_some() || !host.settings.read().await.subscription.speed_selection;
                    queue.finish(&req, results);
                    if retry
                        && let Err(error) = tokio::select! {
                            result=reconsider(&host, &req)=>result,
                            _=host.cancel_token().cancelled()=>Ok(()),
                        }
                    {
                        tracing::debug!(%error,"测速后重新选源失败");
                    }
                }
                Err(error) => {
                    queue.finish(&req, None);
                    tracing::debug!(%error,"资源库测速取消");
                }
            }
            host.emit(crate::scheduler::EVENT_SUBSCRIPTIONS_CHANGED);
            trials.settle(&host, req.sub, req.epoch, matches!(req.kind, Kind::Switch(..))).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn changing_scope_or_exclusions_invalidates_queued_batches() {
        let tmp = tempfile::tempdir().unwrap();
        let h = crate::commands::subscription::tests::host(tmp.path()).await;
        sqlx::raw_sql(
            "INSERT INTO anime(id,name,eps) VALUES(1,'Show',12);
        INSERT INTO subscription(id,anime_id,keyword,status,range_confirmed) VALUES(1,1,'Show','active',1);
        INSERT INTO release(id,subscription_id,guid,title,torrent_url,episode,resolution,subtitle,status,trusted)
        VALUES(1,1,'a','[Test] Show 01','test',1,'1080p','zh-Hans','available',1);",
        )
        .execute(&h.db)
        .await
        .unwrap();
        let req = Request {
            sub: 1,
            epoch: h.gate.epoch(),
            kind: Kind::New,
            batch: false,
            episode: 1,
            ids: vec![1],
        };
        assert_eq!(eligible_sources(&h, &req).await.unwrap().unwrap().sources.len(), 1);
        sqlx::query("UPDATE subscription SET skipped_episodes='1'").execute(&h.db).await.unwrap();
        assert!(eligible_sources(&h, &req).await.unwrap().is_none());
        sqlx::query("UPDATE subscription SET skipped_episodes='',exclude_words='Test'")
            .execute(&h.db)
            .await
            .unwrap();
        assert!(eligible_sources(&h, &req).await.unwrap().unwrap().sources.is_empty());
    }

    #[tokio::test]
    async fn a_new_lock_or_skip_inside_the_pack_cancels_comparison() {
        let tmp = tempfile::tempdir().unwrap();
        let h = crate::commands::subscription::tests::host(tmp.path()).await;
        sqlx::raw_sql(
            "INSERT INTO anime(id,name,eps,air_date) VALUES(1,'Show',12,'2020-01-01');
        INSERT INTO subscription(id,anime_id,keyword,status,range_confirmed) VALUES(1,1,'Show','active',1);
        INSERT INTO release(id,subscription_id,guid,title,torrent_url,episode,ep_to,is_batch,resolution,subtitle,status,trusted)
        VALUES(1,1,'a','Show 01-12','pack',1,12,1,'1080p','zh-Hans','available',1),
              (2,1,'b','Show 04','four',4,NULL,0,'1080p','zh-Hans','available',1);",
        )
        .execute(&h.db)
        .await
        .unwrap();
        let req = Request {
            sub: 1,
            epoch: h.gate.epoch(),
            kind: Kind::New,
            batch: true,
            episode: 1,
            ids: vec![1],
        };
        assert_eq!(eligible_sources(&h, &req).await.unwrap().unwrap().sources.len(), 1);
        sqlx::query("UPDATE subscription SET skipped_episodes='4'").execute(&h.db).await.unwrap();
        assert!(eligible_sources(&h, &req).await.unwrap().is_none());
        sqlx::raw_sql("UPDATE subscription SET skipped_episodes=''; UPDATE release SET status='selected',locked=1 WHERE id=2;")
            .execute(&h.db)
            .await
            .unwrap();
        assert!(eligible_sources(&h, &req).await.unwrap().is_none());
    }

    fn candidate(id: i64) -> Candidate {
        Candidate {
            id,
            episode: Some(1),
            ..Default::default()
        }
    }

    #[test]
    fn coalesce_requests_prioritize_stalls_and_retest_after_epoch_change() {
        let q = Queue::default();
        let (a, b) = (candidate(1), candidate(2));
        let first = || q.request(5, 0, Kind::New, &[&a, &b]);
        assert!(first().is_none());
        assert!(q.request(5, 0, Kind::New, &[&b, &a]).is_none());
        assert!(q.request(6, 0, Kind::Switch(3, true), &[&b]).is_none());
        let switch = q.take().unwrap();
        assert_eq!(switch.sub, 6);
        q.finish(&switch, Some(Speeds::from([(2, Speed::default())])));
        assert!(q.take_bad_ready());
        assert!(!q.take_bad_ready());
        let req = q.take().unwrap();
        assert_eq!(req.sub, 5);
        assert!(first().is_none());
        q.finish(&req, Some(Speeds::from([(1, Speed::default()), (2, Speed { rate: 20, quiet: false })])));
        assert_eq!(first().unwrap()[&2].rate, 20);
        assert!(q.take().is_none());
        assert!(q.request(5, 0, Kind::Switch(1, false), &[&b]).is_none());
        assert!(q.request(5, 1, Kind::New, &[&a, &b]).is_none());
    }

    #[test]
    fn lone_single_starts_immediately_but_bundle_and_replacement_need_evidence() {
        let q = Queue::default();
        let mut a = candidate(1);
        assert!(q.request(1, 0, Kind::New, &[&a]).unwrap().is_empty());
        assert!(q.request(1, 0, Kind::Switch(2, false), &[&a]).is_none());
        a.is_batch = true;
        assert!(q.request(1, 0, Kind::New, &[&a]).is_none());
    }
}
