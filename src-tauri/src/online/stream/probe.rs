//! Short-lived, piece-only probes. Manager::creating serializes add, promotion
//! and last-reader removal against normal playback and cache collection.
use super::*;
use crate::commands::online::load_source;
use crate::library::progress::EpisodeKind;
use crate::online::{
    candidates, heat,
    history::{self, Sample},
};
use tokio::task::JoinSet;

const TTL: Duration = Duration::from_secs(15);
const META: Duration = Duration::from_secs(12);
const WINDOW: Duration = Duration::from_secs(8);
const LIMIT: i64 = HEAD_BYTES + TAIL_BYTES;

#[derive(Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    candidate_id: String,
    state: &'static str,
    rate: i64,
    peers: i32,
    seeds: i32,
    margin: Option<f64>,
    ready: bool,
    first_ms: Option<u64>,
    recommended: bool,
    age_secs: Option<u64>,
}
impl Item {
    fn good(&self) -> bool {
        self.ready && self.margin.is_some_and(|m| m >= 3.) && self.first_ms.is_some_and(|ms| ms <= 4000)
    }
    fn score(&self) -> (u8, u8, bool) {
        let evidence = match self.state {
            "measured" if self.ready => 5,
            "measured" => 4,
            "history" => 3,
            "timeout" => 0,
            _ => 1,
        };
        let margin = self.margin.unwrap_or(0.);
        let tier = if margin >= 3. {
            3
        } else if margin >= 1.5 {
            2
        } else if margin >= 1. {
            1
        } else {
            0
        };
        (evidence, tier, self.first_ms.is_some_and(|ms| ms <= 4000))
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    probe_id: String,
    done: bool,
    items: Vec<Item>,
}
struct Job {
    owner: String,
    anime: i64,
    key: EpisodeKey,
    all: bool,
    epoch: u64,
    snapshot: Mutex<Snapshot>,
    heartbeat: Mutex<Instant>,
    cancel: CancellationToken,
    sources: Mutex<HashMap<String, (String, StreamSourceOwned)>>,
}
impl Job {
    async fn update(&self, item: Item) {
        let mut s = self.snapshot.lock().await;
        if let Some(slot) = s.items.iter_mut().find(|i| i.candidate_id == item.candidate_id) {
            *slot = item;
        }
    }
}
struct Handle {
    path: PathBuf,
    refs: usize,
    episode: (i64, String),
}
#[derive(Default)]
pub(super) struct Pool {
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    handles: Mutex<HashMap<String, Handle>>,
}
impl Pool {
    pub(super) async fn paths(&self) -> Vec<PathBuf> {
        self.handles.lock().await.values().map(|h| h.path.clone()).collect()
    }
    pub(super) async fn promote(&self, hash: &str) -> Option<PathBuf> {
        let handle = self.handles.lock().await.remove(hash)?;
        crate::online::mark_in_use(hash, false);
        Some(handle.path)
    }
    pub(super) async fn revoke(&self, prefix: &str) {
        self.jobs.lock().await.retain(|_, j| {
            if j.owner.starts_with(prefix) {
                j.cancel.cancel();
                false
            } else {
                true
            }
        });
    }
}
fn env() -> &'static str {
    if cfg!(feature = "server") { "nas" } else { "desktop" }
}

impl Manager {
    pub async fn start_probe(&self, host: &Host, owner: String, id: String, anime: i64, key: EpisodeKey, all: bool) -> AppResult<Snapshot> {
        if id.is_empty() || id.len() > 96 {
            return Err(AppError::validation("requestId", "测速标识无效"));
        }
        let mut jobs = self.probes.jobs.lock().await;
        #[cfg(feature = "server")]
        crate::server::check_stream_session().await?;
        if let Some(prev) = jobs.get(&owner) {
            let snap = prev.snapshot.lock().await;
            if snap.probe_id == id {
                return Ok(snap.clone());
            }
            prev.cancel.cancel();
        }
        if jobs.len() >= 32 && !jobs.contains_key(&owner) {
            return Err(AppError::conflict_t("onlineBusy", "测速任务过多"));
        }
        let snapshot = Snapshot {
            probe_id: id,
            items: vec![],
            done: false,
        };
        let j = Arc::new(Job {
            owner: owner.clone(),
            anime,
            key,
            all,
            epoch: host.gate.epoch(),
            snapshot: Mutex::new(snapshot.clone()),
            heartbeat: Mutex::new(Instant::now()),
            cancel: CancellationToken::new(),
            sources: Default::default(),
        });
        jobs.insert(owner, j.clone());
        drop(jobs);
        let h = host.clone();
        Host::spawn(async move {
            let task = h.online.run_probe(&h, j.clone());
            tokio::pin!(task);
            let mut finished = false;
            loop {
                tokio::select! {
                    res=&mut task,if !finished=>{
                        finished=true;
                        if let Err(e)=res{tracing::debug!(error=%e,"测速停止");}
                        let mut snap=j.snapshot.lock().await;
                        snap.done=true;
                        for i in &mut snap.items{
                            if matches!(i.state,"pending"|"testing"){i.state="skipped";}
                        }
                        snap.items.sort_by_key(|i|std::cmp::Reverse(i.score()));
                        if let Some(top)=snap.items.first_mut().filter(|i|i.state=="measured" && (i.ready||i.rate>0)){
                            top.recommended=true;
                        }
                    }
                    _=j.cancel.cancelled()=>break,
                    _=h.cancel_token().cancelled()=>break,
                    _=tokio::time::sleep(Duration::from_secs(1))=>{
                        let settings=h.settings.read().await;
                        if j.heartbeat.lock().await.elapsed()>TTL || h.gate.epoch()!=j.epoch || settings.general.watch_mode!=crate::config::WatchMode::Online || (!j.all && !settings.general.auto_probe){break;}
                    }
                }
            }
            j.cancel.cancel();
            if !finished {
                let _ = task.await;
            }
            h.online.probes.jobs.lock().await.retain(|_, active| !Arc::ptr_eq(active, &j));
        });
        Ok(snapshot)
    }
    pub async fn snapshot(&self, owner: &str, id: &str) -> AppResult<Snapshot> {
        let job = self.probes.jobs.lock().await.get(owner).cloned().ok_or_else(expired)?;
        let snap = job.snapshot.lock().await;
        if snap.probe_id != id {
            return Err(expired());
        }
        *job.heartbeat.lock().await = Instant::now();
        Ok(snap.clone())
    }
    pub async fn cancel_probe(&self, owner: &str, id: &str) {
        let mut jobs = self.probes.jobs.lock().await;
        if let Some(job) = jobs.get(owner)
            && job.snapshot.lock().await.probe_id == id
        {
            job.cancel.cancel();
            jobs.remove(owner);
        }
    }
    pub async fn probe_source(&self, owner: &str, id: Option<&str>, anime: i64, key: &EpisodeKey, candidate: &str, url: &str) -> Option<StreamSourceOwned> {
        let id = id?;
        let job = self.probes.jobs.lock().await.get(owner).cloned()?;
        if job.anime != anime || job.key != *key || job.snapshot.lock().await.probe_id != id {
            return None;
        }
        job.sources.lock().await.get(candidate).filter(|(u, _)| u == url).map(|(_, s)| s.clone())
    }
    pub async fn quality(&self, host: &Host, owner: &str, id: &str, waits: u32, wait_ms: u64, played_ms: u64) -> AppResult<()> {
        let st = self.state.lock().await;
        let l = st.leases.get(id).filter(|l| l.owner == owner).ok_or_else(expired)?;
        let Some(index) = l.file else { return Ok(()) };
        let hash = l.hash.clone();
        let anime = l.anime_id;
        let key = l.key.to_string();
        let rate = st.torrents.get(&hash).and_then(|t| t.meta.as_ref()).map_or(0, |m| m.download_rate);
        drop(st);
        let mut sample = history::recent(host, &hash, anime, &key, env()).await.unwrap_or_default();
        if sample.rate == 0 {
            sample.rate = rate;
        }
        sample.ready = true;
        sample.age_secs = 0;
        sample.waits = waits;
        sample.wait_ms = wait_ms;
        sample.played_ms = played_ms;
        history::record(host, &hash, index, anime, &key, env(), sample).await;
        Ok(())
    }
}

fn duration_seconds(text: &str) -> Option<f64> {
    let mut parts = text.trim().split(':').rev();
    let seconds = parts.next()?.parse::<u64>().ok()?;
    let minutes = parts.next()?.parse::<u64>().ok()?;
    let hours = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() || seconds >= 60 || minutes >= 60 || hours > 24 {
        return None;
    }
    let n = hours * 3600 + minutes * 60 + seconds;
    (n > 0).then_some(n as f64)
}

async fn duration(host: &Host, j: &Job) -> Option<f64> {
    let eps = match j.key.kind {
        EpisodeKind::Ep => host.bangumi.episodes(j.anime).await.ok()?,
        EpisodeKind::Sp => host.bangumi.special_episodes(j.anime).await.ok()?,
    };
    let ep = eps
        .iter()
        .find(|e| EpisodeKey::new(j.key.kind, if j.key.kind == EpisodeKind::Ep { e.ep.unwrap_or(e.sort) } else { e.sort }) == j.key)?;
    duration_seconds(ep.duration.as_deref()?)
}

fn prior(sample: &Sample) -> i32 {
    let trust = 0.5_f64.powf(sample.age_secs as f64 / 300.);
    let smooth = sample.wait_ms < 500 || sample.wait_ms < sample.played_ms / 50;
    let score = if !smooth {
        -100.
    } else if sample.ready {
        100.
    } else if sample.rate > 0 {
        30.
    } else {
        -30.
    };
    (trust * score) as i32
}

impl Manager {
    async fn run_probe(&self, host: &Host, j: Arc<Job>) -> AppResult<()> {
        let list = tokio::select! {
            _=j.cancel.cancelled()=>return Ok(()),
            l=candidates::episode_candidates(host,j.anime,&j.key,false)=>l?,
        };
        let cfg = host.settings.read().await.general.clone();
        let cap = match cfg.probe_concurrency {
            2 => 2,
            10 => 10,
            _ => 5,
        };
        let mut budget = i64::from(cfg.probe_budget_mib.clamp(8, 256)) << 20;
        let mut queue = Vec::new();
        let mut items = Vec::new();
        let mut heat_tasks = JoinSet::new();
        for c in list.candidates {
            let mut item = Item {
                candidate_id: c.id.clone(),
                state: "skipped",
                ..Default::default()
            };
            if c.trusted && c.match_state != candidates::MatchState::NeedsReview {
                let r = candidates::resolve(host, j.anime, &j.key, &c.id).await?;
                let mut score = 0;
                item.state = "pending";
                if let Some(hash) = &r.info_hash
                    && let Some(old) = history::recent(host, hash, j.anime, &j.key.to_string(), env()).await
                {
                    score = prior(&old);
                    item.state = "history";
                    item.age_secs = Some(old.age_secs);
                    item.margin = old.margin;
                    item.rate = old.rate;
                    item.first_ms = old.first_ms;
                    item.ready = old.ready;
                }
                let h = host.clone();
                let release = r.clone();
                let pos = queue.len();
                if pos < 32 {
                    heat_tasks.spawn(async move { (pos, heat::seeds(&h, &release).await.unwrap_or_default()) });
                }
                queue.push((score, 0u32, c.id, r));
            }
            items.push(item);
        }
        j.snapshot.lock().await.items = items;
        let seconds = tokio::time::timeout(Duration::from_secs(1), duration(host, &j)).await.ok().flatten();
        while let Some(Ok((pos, seeds))) = heat_tasks.join_next().await {
            queue[pos].1 = seeds;
        }
        queue.sort_by_key(|(score, seeds, ..)| std::cmp::Reverse((*score, *seeds)));
        if !j.all {
            queue.truncate(10);
        }
        let mut work = queue.into_iter();
        let mut tasks = JoinSet::new();
        let stop = j.cancel.child_token();
        loop {
            while tasks.len() < cap && !stop.is_cancelled() && budget >= LIMIT {
                let Some((_, _, id, r)) = work.next() else { break };
                let h = host.clone();
                let job = j.clone();
                let token = stop.clone();
                if !j.all {
                    budget -= LIMIT;
                }
                tasks.spawn(async move {
                    let mut item = Item {
                        candidate_id: id,
                        state: "testing",
                        ..Default::default()
                    };
                    job.update(item.clone()).await;
                    let result = h.online.measure(&h, &job, &token, &r, &mut item, seconds, cap).await;
                    if item.state == "testing" {
                        item.state = if token.is_cancelled() { "skipped" } else { "timeout" };
                    }
                    if let Err(e) = result {
                        tracing::debug!(error=%e,"候选测速结束");
                    }
                    if !job.all && item.good() {
                        token.cancel();
                    }
                    job.update(item).await;
                });
            }
            if tasks.join_next().await.is_none() {
                break;
            }
        }
        Ok(())
    }

    async fn attach_probe(&self, settings: &Settings, job: &Job, source: StreamSourceOwned, cap: usize) -> AppResult<Option<String>> {
        let _guard = self.creating.lock().await;
        if job.cancel.is_cancelled() || self.closed.load(std::sync::atomic::Ordering::Acquire) {
            return Err(expired());
        }
        let path = self.cache_dir.join(source_dir(&source));
        tokio::fs::create_dir_all(&self.cache_dir).await?;
        if !self.cache_fits(None, Some((path.clone(), LIMIT as u64))).await {
            return Err(AppError::conflict_t("cacheFull", "缓存空间不足"));
        }
        tokio::fs::create_dir_all(&path).await?;
        tokio::fs::write(path.join(MARKER), b"").await?;
        let save = path.clone();
        let hash = self
            .call(settings, move |b| match &source {
                StreamSourceOwned::File(bytes) => b.add(StreamSource::File(bytes), &save),
                StreamSourceOwned::Magnet(m) => b.add(StreamSource::Magnet(m), &save),
            })
            .await?;
        let st = self.state.lock().await;
        if st.torrents.contains_key(&hash) {
            return Ok(None);
        }
        let busy = st.leases.values().any(|l| l.phase != Phase::Ended);
        drop(st);
        let episode = (job.anime, job.key.to_string());
        let mut handles = self.probes.handles.lock().await;
        if let Some(existing) = handles.get_mut(&hash) {
            if existing.episode != episode {
                return Ok(None);
            }
            existing.refs += 1;
        } else {
            let max = if busy { 2 } else { cap };
            if handles.len() >= max {
                drop(handles);
                self.call(settings, move |b| b.remove(&hash, false)).await?;
                return Ok(None);
            }
            handles.insert(hash.clone(), Handle { path, refs: 1, episode });
            crate::online::mark_in_use(&hash, true);
        }
        Ok(Some(hash))
    }
    async fn detach_probe(&self, settings: &Settings, hash: String) {
        let _guard = self.creating.lock().await;
        let mut handles = self.probes.handles.lock().await;
        let Some(entry) = handles.get_mut(&hash) else { return };
        entry.refs -= 1;
        if entry.refs == 0 {
            handles.remove(&hash);
            drop(handles);
            crate::online::mark_in_use(&hash, false);
            let _ = self.call(settings, move |b| b.remove(&hash, false)).await;
        }
    }
    #[allow(clippy::too_many_arguments)]
    async fn measure(
        &self,
        host: &Host,
        job: &Job,
        stop: &CancellationToken,
        r: &FoundRelease,
        item: &mut Item,
        seconds: Option<f64>,
        cap: usize,
    ) -> AppResult<()> {
        let start = Instant::now();
        let source = tokio::select! {
            _=stop.cancelled()=>return Ok(()),
            result=tokio::time::timeout(META,load_source(host,job.anime,r))=>result.map_err(|_|expired())??,
        };
        let settings = host.settings.read().await.clone();
        if stop.is_cancelled() {
            return Ok(());
        }
        let Some(hash) = self.attach_probe(&settings, job, source.clone(), cap).await? else {
            item.state = "skipped";
            return Ok(());
        };
        host.online.ensure_driver(host);
        job.sources.lock().await.insert(item.candidate_id.clone(), (r.torrent_url.clone(), source));
        let outcome = self.observe(&settings, job, stop, &hash, item, seconds, start).await;
        if let Ok(index) = outcome
            && item.state == "measured"
        {
            let sample = Sample {
                rate: item.rate,
                ready: item.ready,
                margin: item.margin,
                first_ms: item.first_ms,
                ..Default::default()
            };
            history::record(host, &hash, index, job.anime, &job.key.to_string(), env(), sample).await;
        }
        if item.ready && !job.all && !job.cancel.is_cancelled() && (item.good() || cap == 10) {
            let h = host.clone();
            let cancel = job.cancel.clone();
            Host::spawn(async move {
                tokio::select! {_=cancel.cancelled()=>{},_=tokio::time::sleep(TTL)=>{}}
                h.online.detach_probe(&settings, hash).await;
            });
        } else {
            self.detach_probe(&settings, hash).await;
        }
        outcome.map(|_| ())
    }
}

fn probe_pieces(meta: &StreamMeta, file: &StreamFile) -> Vec<i32> {
    let mut pieces = BTreeSet::new();
    for (a, b) in [(0, HEAD_BYTES.min(file.size)), ((file.size - TAIL_BYTES).max(0), file.size)] {
        if let Some((first, last)) = meta.pieces_for(file, a, b) {
            pieces.extend(first..=last);
        }
    }
    pieces.into_iter().collect()
}

impl Manager {
    #[allow(clippy::too_many_arguments)]
    async fn observe(
        &self,
        settings: &Settings,
        job: &Job,
        stop: &CancellationToken,
        hash: &str,
        item: &mut Item,
        seconds: Option<f64>,
        start: Instant,
    ) -> AppResult<i32> {
        let backend = self.backend(settings).await?;
        let mut target = None;
        let mut baseline = 0;
        let mut payload_start = 0;
        let mut began = Instant::now();
        loop {
            tokio::select! {_=stop.cancelled()=>return Err(expired()),_=tokio::time::sleep(Duration::from_millis(250))=>{}}
            {
                let state = self.state.lock().await;
                if state
                    .leases
                    .values()
                    .any(|l| l.phase == Phase::Buffering || (l.phase == Phase::Ready && l.buffered_ahead < HEAD_BYTES))
                {
                    item.state = "skipped";
                    return Err(expired());
                }
            }
            let h = hash.to_owned();
            let b = backend.clone();
            let meta = tokio::task::spawn_blocking(move || b.meta(&h)).await.map_err(|_| expired())??;
            item.peers = meta.peers;
            item.seeds = meta.seeds;
            if meta.error.is_some() {
                return Err(expired());
            }
            if !meta.has_metadata || meta.piece_length <= 0 {
                if start.elapsed() >= META {
                    return Err(expired());
                }
                job.update(item.clone()).await;
                continue;
            }
            let initializing = target.is_none();
            if initializing {
                let (choice, options) = choose_file(&meta, job.key.main_episode());
                let Some(index) = choice else {
                    item.state = "skipped";
                    return Err(expired());
                };
                if options
                    .iter()
                    .any(|o| o.index == index && o.episode.is_some() && o.episode != job.key.main_episode())
                {
                    item.state = "skipped";
                    return Err(expired());
                }
                let file = meta.files.iter().find(|f| f.index == index).ok_or_else(expired)?;
                let pieces = probe_pieces(&meta, file);
                if pieces.is_empty() || meta.piece_length > LIMIT {
                    item.state = "skipped";
                    return Err(expired());
                }
                target = Some((file.clone(), pieces));
            }
            let (file, pieces) = target.as_ref().ok_or_else(expired)?;
            let h = hash.to_owned();
            let b = backend.clone();
            let first = pieces[0];
            let last = pieces[pieces.len() - 1];
            let have = tokio::task::spawn_blocking(move || b.have(&h, first, last)).await.map_err(|_| expired())??;
            let mut bytes = 0;
            item.ready = true;
            for &p in pieces {
                if have.get((p - first) as usize) == Some(&true) {
                    let (a, b) = meta.piece_range_in_file(file, p);
                    bytes += b - a;
                } else {
                    item.ready = false;
                }
            }
            if initializing {
                baseline = bytes;
                payload_start = meta.payload;
                began = Instant::now();
                let _guard = self.creating.lock().await;
                if !self.probes.handles.lock().await.contains_key(hash) || stop.is_cancelled() {
                    return Err(expired());
                }
                let h = hash.to_owned();
                let wanted = pieces.clone();
                self.call(settings, move |b| b.set_deadlines(&h, &wanted, &vec![300; wanted.len()])).await?;
            }
            if bytes > baseline {
                item.first_ms.get_or_insert(start.elapsed().as_millis() as u64);
                item.rate = ((bytes - baseline) as f64 / began.elapsed().as_secs_f64().max(0.25)) as i64;
                item.margin = seconds.map(|s| item.rate as f64 * s / file.size.max(1) as f64);
            }
            let payload = (meta.payload - payload_start).max(0);
            if item.ready || began.elapsed() >= WINDOW || payload >= LIMIT + 2 * meta.piece_length {
                tracing::info!(
                    payload,
                    verified = bytes - baseline,
                    elapsed_ms = began.elapsed().as_millis() as u64,
                    ready = item.ready,
                    "在线测速完成"
                );
                item.state = if item.ready || item.rate > 0 { "measured" } else { "timeout" };
                return Ok(file.index);
            }
            job.update(item.clone()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_times() {
        assert_eq!(duration_seconds("00:23:40"), Some(1420.));
        assert_eq!(duration_seconds("24:00"), Some(1440.));
        assert_eq!(duration_seconds("00:00"), None);
        assert_eq!(duration_seconds("23:75"), None);
    }
    #[test]
    fn no_early_stop_without_verified_playback() {
        let mut item = Item {
            first_ms: Some(1200),
            margin: Some(4.),
            ..Default::default()
        };
        assert!(!item.good());
        item.ready = true;
        assert!(item.good());
        item.first_ms = Some(5000);
        assert!(!item.good());
    }
}
