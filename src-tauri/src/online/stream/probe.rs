//! Continuous sampling with live ranking. Keep all samples until selection or dismissal. Manager::creating serializes add, promotion
//! and last-reader removal against normal playback and cache collection.
use super::*;
use crate::commands::online::load_source;
use crate::library::progress::EpisodeKind;
use crate::online::{
    candidates, heat,
    history::{self, Sample},
};
use tokio::task::JoinSet;

const WARM_LIMIT: usize = 2;
const TTL: Duration = Duration::from_secs(15);
pub(crate) const WINDOW: Duration = Duration::from_secs(24);
const SAMPLE_BYTES: i64 = HEAD_BYTES + TAIL_BYTES;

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
    complete: bool,
    no_progress: bool,
    upload_rate: i64,
    first_ms: Option<u64>,
    unsupported: bool,
    recommended: bool,
    warming: bool,
    age_secs: Option<u64>,
}
impl Item {
    // A quiet interval dilutes the measured average, it never erases earlier pieces.
    fn update_rate(&mut self, downloaded: i64, elapsed: Duration, size: i64, seconds: Option<f64>) {
        self.rate = (downloaded.max(0) as f64 / elapsed.as_secs_f64().max(0.25)) as i64;
        self.margin = seconds.map(|s| self.rate as f64 * s / size.max(1) as f64);
    }

    fn score(&self) -> (u8, u8, bool, i64) {
        let evidence = match self.state {
            "measured" | "testing" if self.complete => 6,
            "measured" | "testing" if self.ready => 5,
            "measured" | "testing" if self.rate > 0 => 4,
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
        (evidence, tier, self.first_ms.is_some_and(|ms| ms <= 4000), self.rate)
    }
}
#[derive(Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    probe_id: String,
    done: bool,
    batch: usize,
    batches: usize,
    elapsed_secs: u64,
    #[serde(skip)]
    started: Option<Instant>,
    items: Vec<Item>,
}
impl Snapshot {
    fn rank(&mut self, done: bool) {
        self.done = done;
        if let Some(start) = self.started {
            self.elapsed_secs = start.elapsed().min(WINDOW).as_secs();
        }
        for item in &mut self.items {
            item.recommended = false;
            if done && matches!(item.state, "pending" | "connecting" | "testing") {
                item.state = "skipped";
            }
        }
        self.items.sort_by_key(|item| (item.unsupported, std::cmp::Reverse(item.score())));
        if let Some(top) = self.items.first_mut().filter(|item| !item.unsupported) {
            top.recommended = match top.state {
                "measured" | "testing" => top.ready || top.rate > 0,
                "history" => top.ready,
                _ => false,
            };
        }
    }
}

struct Job {
    owner: String,
    anime: i64,
    key: EpisodeKey,
    all: bool,
    allow_mkv: bool,
    epoch: u64,
    snapshot: Mutex<Snapshot>,
    heartbeat: Mutex<Instant>,
    cancel: CancellationToken,
    sources: Mutex<HashMap<String, Held>>,
}

struct Held {
    url: String,
    source: StreamSourceOwned,
    hash: String,
    active: bool,
    index: Option<i32>,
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
    active: usize,
    reserved: Option<(i32, PathBuf, u64)>,
    promoted: bool,
    sampling: Option<(PathBuf, u64)>,
    episode: (i64, String),
}
#[derive(Default)]
pub(super) struct Pool {
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    handles: Mutex<HashMap<String, Handle>>,
}
impl Pool {
    pub(super) async fn matches_picker(&self, owner: &str, id: &str, anime: i64, key: &EpisodeKey) -> bool {
        let Some(job) = self.jobs.lock().await.get(owner).cloned() else {
            return false;
        };
        job.anime == anime && job.key == *key && !job.cancel.is_cancelled() && job.snapshot.lock().await.probe_id == id
    }
    pub(super) async fn paths(&self) -> Vec<PathBuf> {
        self.handles.lock().await.values().map(|h| h.path.clone()).collect()
    }
    pub(super) async fn reservations(&self) -> HashMap<PathBuf, u64> {
        self.handles
            .lock()
            .await
            .values()
            .filter(|h| !h.promoted)
            .filter_map(|h| h.reserved.as_ref().map(|(_, path, size)| (path.clone(), *size)).or_else(|| h.sampling.clone()))
            .collect()
    }
    pub(super) async fn contains(&self, hash: &str) -> bool {
        self.handles.lock().await.contains_key(hash)
    }
    pub(super) async fn promote(&self, hash: &str) -> Option<(PathBuf, Vec<i32>)> {
        let mut handles = self.handles.lock().await;
        let handle = handles.get_mut(hash).filter(|h| !h.promoted)?;
        handle.promoted = true;
        Some((handle.path.clone(), handle.reserved.as_ref().map(|(index, ..)| *index).into_iter().collect()))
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
    if cfg!(target_os = "android") {
        "android"
    } else if cfg!(feature = "server") {
        "nas"
    } else {
        "desktop"
    }
}

impl Manager {
    #[allow(clippy::too_many_arguments)]
    pub async fn start_probe(&self, host: &Host, owner: String, id: String, anime: i64, key: EpisodeKey, all: bool, allow_mkv: bool) -> AppResult<Snapshot> {
        if id.is_empty() || id.len() > 96 {
            return Err(AppError::validation("requestId", "测速标识无效"));
        }
        let mut jobs = self.probes.jobs.lock().await;
        #[cfg(target_os = "android")]
        crate::android::check_active()?;
        #[cfg(feature = "server")]
        crate::server::check_stream_session().await?;
        let mut sources = HashMap::new();
        if let Some(prev) = jobs.get(&owner) {
            let snap = prev.snapshot.lock().await;
            if snap.probe_id == id {
                return Ok(snap.clone());
            }
            // A manual re-test takes ownership of the existing samples.
            if snap.done && prev.anime == anime && prev.key == key {
                sources = std::mem::take(&mut *prev.sources.lock().await);
            }
            prev.cancel.cancel();
        }
        if jobs.len() >= 32 && !jobs.contains_key(&owner) {
            return Err(AppError::conflict_t("onlineBusy", "测速任务过多"));
        }
        let snapshot = Snapshot {
            probe_id: id,
            ..Default::default()
        };
        let j = Arc::new(Job {
            owner: owner.clone(),
            anime,
            key,
            all,
            allow_mkv,
            epoch: host.gate.epoch(),
            snapshot: Mutex::new(snapshot.clone()),
            heartbeat: Mutex::new(Instant::now()),
            cancel: CancellationToken::new(),
            sources: Mutex::new(sources),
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
                        finished = true;
                        if let Err(e) = res {
                            tracing::debug!(error = %e, "测速停止");
                        }
                        let settings = h.settings.read().await.clone();
                        let mut result = j.snapshot.lock().await.clone();
                        result.rank(true);
                        h.online.warm_ranked(&settings, &j, &mut result.items).await;
                        *j.snapshot.lock().await = result;
                    }
                    _=j.cancel.cancelled()=>break,
                    _=h.cancel_token().cancelled()=>break,
                    _=tokio::time::sleep(Duration::from_secs(1))=>{
                        let settings=h.settings.read().await;
                        if j.heartbeat.lock().await.elapsed() > TTL
                            || h.gate.epoch() != j.epoch
                            || settings.general.watch_mode != crate::config::WatchMode::Online
                            || (!j.all && !settings.general.auto_probe)
                        {
                            break;
                        }
                    }
                }
            }
            j.cancel.cancel();
            if !finished {
                let _ = task.await;
            }
            let settings = h.settings.read().await.clone();
            let _guard = h.online.creating.lock().await;
            let sources = std::mem::take(&mut *j.sources.lock().await);
            for held in sources.into_values() {
                h.online.detach_probe(&settings, held).await;
            }
            h.online.cache_fits(None, None).await;
            drop(_guard);
            h.online.probes.jobs.lock().await.retain(|_, active| !Arc::ptr_eq(active, &j));
        });
        Ok(snapshot)
    }
    pub async fn snapshot(&self, owner: &str, id: &str) -> AppResult<Snapshot> {
        let job = self.probes.jobs.lock().await.get(owner).cloned().ok_or_else(expired)?;
        let mut snap = job.snapshot.lock().await;
        if snap.probe_id != id {
            return Err(expired());
        }
        *job.heartbeat.lock().await = Instant::now();
        // Re-rank a consistent set of samples on each poll. Stable ties retain
        // the previous display order. Never finalize an in-flight item here.
        if !snap.done {
            snap.rank(false);
        }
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
        job.sources
            .lock()
            .await
            .get(candidate)
            .filter(|held| held.url == url)
            .map(|held| held.source.clone())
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
        let mut sample = history::recent_file(host, &hash, Some(index), anime, &key, env()).await.unwrap_or_default();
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

fn concurrency(configured: u32, candidates: usize) -> usize {
    if configured == 0 { candidates } else { configured as usize }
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
            l=candidates::episode_candidates_complete(host,j.anime,&j.key)=>l?,
        };
        let configured = host.settings.read().await.general.probe_concurrency;
        let mut queue = Vec::new();
        let mut items = Vec::new();
        let mut heat_tasks = JoinSet::new();
        for c in list.candidates {
            let mut item = Item {
                candidate_id: c.id.clone(),
                state: "skipped",
                ..Default::default()
            };
            if j.cancel.is_cancelled() {
                return Ok(());
            }
            if c.trusted && c.match_state != candidates::MatchState::NeedsReview {
                let r = candidates::resolve(host, j.anime, &j.key, &c.id).await?;
                let mut score = 0;
                item.state = "pending";
                if let Some(hash) = &r.info_hash
                    && let Some(old) = history::recent(host, hash, j.anime, &j.key.to_string(), env()).await
                {
                    score = prior(&old);
                    item.state = "history";
                    item.recommended = score > 0 && old.ready && !items.iter().any(|i: &Item| i.recommended);
                    item.age_secs = Some(old.age_secs);
                    item.margin = old.margin;
                    item.rate = old.rate;
                    item.first_ms = old.first_ms;
                    item.ready = old.ready;
                }
                let h = host.clone();
                let release = r.clone();
                let pos = queue.len();
                if configured != 0 && (release.seeds.is_some() || release.torrent_url.starts_with("magnet:")) {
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
        let cap = concurrency(configured, queue.len());
        let batched = cap < queue.len();
        let batches = queue.chunks(cap.max(1));
        let count = batches.len();
        for (pos, batch) in batches.enumerate() {
            let start = Instant::now();
            let deadline = start + WINDOW;
            {
                let mut snapshot = j.snapshot.lock().await;
                snapshot.batch = pos + 1;
                snapshot.batches = count;
                snapshot.started = Some(start);
            }
            let mut tasks = JoinSet::new();
            for (_, _, id, r) in batch {
                let h = host.clone();
                let job = j.clone();
                let r = r.clone();
                let mut item = Item {
                    candidate_id: id.clone(),
                    state: "connecting",
                    ..Default::default()
                };
                tasks.spawn(async move {
                    job.update(item.clone()).await;
                    let result = h.online.measure(&h, &job, &r, &mut item, seconds, deadline).await;
                    if matches!(item.state, "connecting" | "testing") {
                        item.state = if item.rate > 0 || item.ready { "measured" } else { "timeout" };
                    }
                    if let Err(e) = result {
                        tracing::debug!(error=%e,"候选测速结束");
                    }
                    job.update(item).await;
                });
            }
            while tasks.join_next().await.is_some() {}
            if j.cancel.is_cancelled() {
                return Ok(());
            }
            if batched && pos + 1 < count {
                let settings = host.settings.read().await.clone();
                for (_, _, id, _) in batch {
                    self.stop_sampling(&settings, &j, id).await;
                }
            }
        }
        Ok(())
    }

    async fn attach_probe(&self, settings: &Settings, job: &Job, source: StreamSourceOwned) -> AppResult<Option<String>> {
        let _guard = self.creating.lock().await;
        if job.cancel.is_cancelled() || self.closed.load(std::sync::atomic::Ordering::Acquire) {
            return Err(expired());
        }
        let (hash, path) = self.add_source(settings, source, SAMPLE_BYTES as u64).await?;
        let st = self.state.lock().await;
        if st.torrents.contains_key(&hash) {
            return Ok(None);
        }
        drop(st);
        let episode = (job.anime, job.key.to_string());
        let mut handles = self.probes.handles.lock().await;
        if let Some(existing) = handles.get_mut(&hash) {
            if existing.episode != episode {
                return Ok(None);
            }
            existing.refs += 1;
            existing.active += 1;
            drop(handles);
            let h = hash.clone();
            let _ = self.call(settings, move |b| b.set_upload_only(&h, false)).await;
        } else {
            handles.insert(
                hash.clone(),
                Handle {
                    path,
                    refs: 1,
                    active: 1,
                    reserved: None,
                    promoted: false,
                    sampling: None,
                    episode,
                },
            );
            crate::online::mark_in_use(&hash, true);
        }
        Ok(Some(hash))
    }

    async fn warm_ranked(&self, settings: &Settings, job: &Job, items: &mut [Item]) {
        let mut warm = 0;
        let mut tail = items.len();
        for rank in 0..items.len() {
            if job.cancel.is_cancelled() {
                break;
            }
            let item = &items[rank];
            let id = &item.candidate_id;
            let target = job.sources.lock().await.get(id).and_then(|s| s.index.map(|index| (s.hash.clone(), index)));
            if warm < WARM_LIMIT
                && item.state == "measured"
                && !item.unsupported
                && let Some((hash, index)) = target
                && self.resume_sample(settings, job, id).await.is_ok()
            {
                // Keep fast peers connected. Only reclaim lower ranks on actual
                // pressure. stop_sampling drops this job's demand, never its sample
                // or another viewer's reservation. Each lower rank yields once.
                while !job.cancel.is_cancelled() {
                    match self.warm_transfer(settings, &hash, index, item.ready).await {
                        Ok(()) => {
                            items[rank].warming = true;
                            warm += 1;
                            break;
                        }
                        Err(AppError::Localized { key: "cacheFull", .. }) if tail > rank + 1 => {
                            tail -= 1;
                            self.stop_sampling(settings, job, &items[tail].candidate_id).await;
                        }
                        Err(_) => break,
                    }
                }
            }
            if !items[rank].warming {
                self.stop_sampling(settings, job, &items[rank].candidate_id).await;
            }
        }
    }

    // Reserve the remaining space before enabling a file, including during a probe.
    async fn warm_transfer(&self, settings: &Settings, hash: &str, index: i32, ready: bool) -> AppResult<()> {
        let _guard = self.creating.lock().await;
        let h = hash.to_owned();
        let meta = self.call(settings, move |b| b.meta(&h)).await?;
        let file = meta.files.iter().find(|f| f.index == index).ok_or_else(expired)?;
        let reserved = {
            let mut handles = self.probes.handles.lock().await;
            let handle = handles.get_mut(hash).filter(|h| !h.promoted).ok_or_else(expired)?;
            if let Some((existing, ..)) = handle.reserved {
                if existing != index {
                    return Err(expired());
                }
                true
            } else {
                let path = safe_join(&handle.path, &file.path).ok_or_else(expired)?;
                handle.reserved = Some((index, path, file.size.max(0) as u64));
                false
            }
        };
        let result = if reserved || self.cache_fits(None, None).await {
            let hash = hash.to_owned();
            let (pieces, deadlines) = transfer_plan(&meta, file, ready);
            self.call(settings, move |b| {
                b.set_upload_only(&hash, false)?;
                if !reserved {
                    b.set_files(&hash, &[index])?;
                }
                if let Err(error) = b.set_deadlines(&hash, &pieces, &deadlines) {
                    tracing::debug!(%error, "预缓冲将按默认顺序继续");
                }
                Ok(())
            })
            .await
        } else {
            Err(AppError::conflict_t("cacheFull", "缓存空间不足"))
        };
        if !reserved
            && result.is_err()
            && let Some(handle) = self.probes.handles.lock().await.get_mut(hash).filter(|h| !h.promoted)
        {
            handle.reserved = None;
        }
        result
    }

    // All changes to download demand are serialized with promotion. Holding
    // previously verified pieces does not require continuing the download.
    async fn resume_sample(&self, settings: &Settings, job: &Job, id: &str) -> AppResult<()> {
        let _guard = self.creating.lock().await;
        let mut sources = job.sources.lock().await;
        let held = sources.get_mut(id).ok_or_else(expired)?;
        let mut handles = self.probes.handles.lock().await;
        let handle = handles
            .get_mut(&held.hash)
            .filter(|h| !h.promoted && !job.cancel.is_cancelled())
            .ok_or_else(expired)?;
        if !held.active {
            let hash = held.hash.clone();
            if handle.active == 0 {
                self.call(settings, move |b| b.set_upload_only(&hash, false)).await?;
            }
            held.active = true;
            handle.active += 1;
        }
        Ok(())
    }

    async fn stop_sampling(&self, settings: &Settings, job: &Job, id: &str) {
        let _guard = self.creating.lock().await;
        if let Some(held) = job.sources.lock().await.get_mut(id) {
            self.release_demand(settings, held).await;
        }
    }

    async fn release_demand(&self, settings: &Settings, held: &mut Held) {
        if !std::mem::take(&mut held.active) {
            return;
        }
        let mut handles = self.probes.handles.lock().await;
        let Some(handle) = handles.get_mut(&held.hash) else { return };
        handle.active -= 1;
        if handle.promoted || handle.active != 0 {
            return;
        }
        handle.sampling = None;
        let reset = handle.reserved.take().is_some();
        let hash = held.hash.clone();
        drop(handles);
        let _ = self
            .call(settings, move |b| {
                b.set_upload_only(&hash, true)?;
                if reset {
                    b.set_files(&hash, &[])?;
                }
                Ok(())
            })
            .await;
    }

    // Called under creating. Drop only this picker's competing reservations
    // before file admission. The selected handle has already been promoted.
    pub(super) async fn release_alternatives(&self, settings: &Settings, owner: &str, id: &str, anime: i64, key: &EpisodeKey, winner: &str) {
        let Some(job) = self.probes.jobs.lock().await.get(owner).cloned() else {
            return;
        };
        if job.anime != anime || job.key != *key || job.snapshot.lock().await.probe_id != id {
            return;
        }
        job.cancel.cancel();
        let others: Vec<_> = job
            .sources
            .lock()
            .await
            .extract_if(|_, held| held.hash != winner)
            .map(|(_, held)| held)
            .collect();
        for other in others {
            self.detach_probe(settings, other).await;
        }
        self.cache_fits(None, None).await;
    }

    // Caller holds creating for the entire batch, including the final disk sweep.
    async fn detach_probe(&self, settings: &Settings, mut held: Held) {
        self.release_demand(settings, &mut held).await;
        let hash = held.hash;
        let mut handles = self.probes.handles.lock().await;
        let Some(entry) = handles.get_mut(&hash) else { return };
        entry.refs -= 1;
        if entry.refs == 0 {
            let promoted = entry.promoted;
            handles.remove(&hash);
            drop(handles);
            crate::online::mark_in_use(&hash, false);
            if !promoted {
                let _ = self.call(settings, move |b| b.remove(&hash, false)).await;
            }
        }
    }

    async fn measure(&self, host: &Host, job: &Job, r: &FoundRelease, item: &mut Item, seconds: Option<f64>, deadline: Instant) -> AppResult<()> {
        let settings = host.settings.read().await.clone();
        let cached = job.sources.lock().await.get(&item.candidate_id).map(|held| held.hash.clone());
        let hash = if let Some(hash) = cached {
            self.resume_sample(&settings, job, &item.candidate_id).await?;
            hash
        } else {
            let source = tokio::select! {
                _=job.cancel.cancelled()=>return Ok(()),
                result=tokio::time::timeout_at(deadline.into(),load_source(host,job.anime,r))=>result.map_err(|_|expired())??,
            };
            host.online.ensure_driver(host);
            let Some(hash) = self.attach_probe(&settings, job, source.clone()).await? else {
                item.state = "skipped";
                return Ok(());
            };
            job.sources.lock().await.insert(
                item.candidate_id.clone(),
                Held {
                    url: r.torrent_url.clone(),
                    source,
                    hash: hash.clone(),
                    active: true,
                    index: None,
                },
            );
            hash
        };
        let published_episode = if candidates::match_state(r, &job.key) == Some(candidates::MatchState::Single) {
            crate::providers::release_parser::parse_title(&r.title).episode.map(i64::from)
        } else {
            None
        };
        let outcome = self.observe(&settings, job, &hash, item, seconds, deadline, published_episode).await;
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
        outcome.map(|_| ())
    }
}

fn probe_file(meta: &StreamMeta, episode: Option<i64>, published_episode: Option<i64>) -> Option<i32> {
    let (choice, options) = choose_file(meta, episode);
    let index = choice?;
    let file_episode = options.iter().find(|o| o.index == index)?.episode;
    // A trusted single release may use series numbering in its title and its only video.
    let published_match = options.len() == 1 && file_episode == published_episode;
    (file_episode.is_none() || file_episode == episode || published_match).then_some(index)
}

// Keep the seek index and initial playback range first, then extend the contiguous prefix.
fn transfer_plan(meta: &StreamMeta, file: &StreamFile, ready: bool) -> (Vec<i32>, Vec<i32>) {
    if !ready {
        let startup = probe_pieces(meta, file);
        let deadlines = vec![300; startup.len()];
        return (startup, deadlines);
    }
    let pieces = warm_pieces(meta, file);
    let deadlines = (0..pieces.len()).map(|n| 300 + 60 * n as i32).collect();
    (pieces, deadlines)
}

fn warm_pieces(meta: &StreamMeta, file: &StreamFile) -> Vec<i32> {
    let mut pieces = probe_pieces(meta, file);
    if let Some((first, last)) = meta.pieces_for(file, HEAD_BYTES, WINDOW_BYTES.min(file.size)) {
        for p in first..=last {
            if pieces.len() >= MAX_DEADLINE_PIECES {
                break;
            }
            if !pieces.contains(&p) {
                pieces.push(p);
            }
        }
    }
    pieces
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
        hash: &str,
        item: &mut Item,
        seconds: Option<f64>,
        deadline: Instant,
        published_episode: Option<i64>,
    ) -> AppResult<i32> {
        let backend = self.backend(settings).await?;
        let mut target = None;
        let mut baseline = 0;
        let mut last_bytes = 0;
        let mut last_progress = Instant::now();
        let start = deadline - WINDOW;
        let mut reading_ahead = false;
        loop {
            tokio::select! {
                _ = job.cancel.cancelled() => return Err(expired()),
                _ = tokio::time::sleep_until((Instant::now() + Duration::from_millis(250)).min(deadline).into()) => {}
            }
            // A buffering lease may belong to another tab or a next-episode
            // preload. Only the owning picker can end this measurement.
            let h = hash.to_owned();
            let b = backend.clone();
            let meta = tokio::task::spawn_blocking(move || b.meta(&h)).await.map_err(|_| expired())??;
            item.peers = meta.peers;
            item.upload_rate = meta.upload_rate;
            item.seeds = meta.seeds;
            if meta.error.is_some() {
                return Err(expired());
            }
            if !meta.has_metadata || meta.piece_length <= 0 {
                if Instant::now() >= deadline {
                    return Err(expired());
                }
                job.update(item.clone()).await;
                continue;
            }
            let initializing = target.is_none();
            if initializing {
                let index = probe_file(&meta, job.key.main_episode(), published_episode);
                let Some(index) = index else {
                    item.state = "skipped";
                    return Err(expired());
                };
                let file = meta.files.iter().find(|f| f.index == index).ok_or_else(expired)?;
                item.unsupported = !job.allow_mkv && file.path.to_ascii_lowercase().ends_with(".mkv");
                let pieces = probe_pieces(&meta, file);
                if pieces.is_empty() {
                    item.state = "skipped";
                    return Err(expired());
                }
                target = Some((file.clone(), pieces));
            }
            let (file, startup) = target.as_ref().ok_or_else(expired)?;
            let h = hash.to_owned();
            let b = backend.clone();
            let first = startup[0];
            let last = startup[startup.len() - 1];
            let have = tokio::task::spawn_blocking(move || b.have(&h, first, last)).await.map_err(|_| expired())??;
            let verified = |p: i32| have.get((p - first) as usize) == Some(&true);
            let bytes: i64 = (first..=last)
                .filter(|&p| verified(p))
                .map(|p| {
                    let (a, b) = meta.piece_range_in_file(file, p);
                    b - a
                })
                .sum();
            item.ready = startup.iter().all(|&p| verified(p));
            if initializing {
                baseline = bytes;
                last_bytes = bytes;
                if let Some(held) = job.sources.lock().await.get_mut(&item.candidate_id) {
                    held.index = Some(file.index);
                }
                item.state = "testing";
            }
            if bytes > last_bytes {
                item.first_ms.get_or_insert(start.elapsed().as_millis() as u64);
                last_progress = Instant::now();
                last_bytes = bytes;
            }
            item.complete = bytes >= file.size;
            item.no_progress = !item.complete && bytes > baseline && last_progress.elapsed() >= Duration::from_secs(5);
            item.update_rate(bytes - baseline, start.elapsed(), file.size, seconds);
            if item.complete || Instant::now() >= deadline {
                item.state = if bytes > 0 { "measured" } else { "timeout" };
                tracing::info!(
                    candidate = %item.candidate_id,
                    rate = item.rate,
                    upload = item.upload_rate,
                    verified = bytes - baseline,
                    elapsed_ms = start.elapsed().as_millis() as u64,
                    ready = item.ready,
                    "在线测速完成"
                );
                return Ok(file.index);
            }
            // A BT seed disconnects as soon as all wanted pieces are present.
            // Keep the file wanted from the start, with the head and tail urgent.
            // HTTP web seeds read sequentially, so restrict their first ranges
            // to the head and tail or the index can wait behind the whole video.
            if item.ready && !reading_ahead {
                if self.warm_transfer(settings, hash, file.index, true).await.is_err() {
                    item.state = "measured";
                    return Ok(file.index);
                }
                reading_ahead = true;
            } else if initializing && (meta.has_web_seeds || self.warm_transfer(settings, hash, file.index, false).await.is_err()) {
                let _guard = self.creating.lock().await;
                if job.cancel.is_cancelled() {
                    return Err(expired());
                }
                {
                    let mut handles = self.probes.handles.lock().await;
                    let handle = handles.get_mut(hash).filter(|h| !h.promoted).ok_or_else(expired)?;
                    let path = safe_join(&handle.path, &file.path).ok_or_else(expired)?;
                    handle.sampling = Some((path, SAMPLE_BYTES.min(file.size) as u64));
                }
                if !self.cache_fits(None, None).await {
                    item.state = "skipped";
                    return Err(expired());
                }
                let h = hash.to_owned();
                let wanted = startup.clone();
                self.call(settings, move |b| b.set_deadlines(&h, &wanted, &vec![300; wanted.len()])).await?;
            }
            job.update(item.clone()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(aninest_lt)]
    fn job(owner: &str) -> Arc<Job> {
        Arc::new(Job {
            owner: owner.into(),
            anime: 1,
            key: EpisodeKey::main(1),
            all: true,
            allow_mkv: true,
            epoch: 0,
            snapshot: Mutex::new(Snapshot {
                probe_id: "job".into(),
                ..Default::default()
            }),
            heartbeat: Mutex::new(Instant::now()),
            cancel: CancellationToken::new(),
            sources: Default::default(),
        })
    }

    #[cfg(aninest_lt)]
    #[tokio::test]
    async fn warming_reclaims_lower_ranked_demand_without_losing_samples() {
        let dir = tempfile::tempdir().unwrap();
        let m = Manager::new(dir.path().join("cache"));
        let settings = Settings::default();
        let picker = job("picker");
        let mut snap = Snapshot::default();
        for (name, rate) in [("a", 1), ("b", 2), ("c", 3)] {
            let source = StreamSourceOwned::File(
                format!("d4:infod6:lengthi16384e4:name5:{name}.mp412:piece lengthi16384e6:pieces20:123456789012345678907:privatei1eee").into_bytes(),
            );
            let hash = m.attach_probe(&settings, &picker, source.clone()).await.unwrap().unwrap();
            picker.sources.lock().await.insert(
                name.into(),
                Held {
                    url: String::new(),
                    source,
                    hash: hash.clone(),
                    index: Some(0),
                    active: true,
                },
            );
            snap.items.push(Item {
                candidate_id: name.into(),
                state: "measured",
                rate,
                ..Default::default()
            });
            if name != "c" {
                m.warm_transfer(&settings, &hash, 0, true).await.unwrap();
            }
        }
        let slow = picker.sources.lock().await["a"].hash.clone();
        // Simulate a full reservation without writing gigabytes of test data.
        m.probes.handles.lock().await.get_mut(&slow).unwrap().reserved.as_mut().unwrap().2 = CACHE_QUOTA;
        snap.rank(true);
        m.warm_ranked(&settings, &picker, &mut snap.items).await;
        let warm = snap.items.iter().filter(|i| i.warming).map(|i| i.candidate_id.as_str()).collect::<Vec<_>>();
        assert_eq!(warm, ["c", "b"]);
        assert_eq!(m.probes.paths().await.len(), 3);
        assert_eq!(m.probes.handles.lock().await[&slow].active, 0);
        for held in std::mem::take(&mut *picker.sources.lock().await).into_values() {
            m.detach_probe(&settings, held).await;
        }
        m.shutdown().await;
    }

    #[cfg(aninest_lt)]
    #[tokio::test]
    async fn shared_demand_and_picker_reservations_are_independent() {
        let tmp = tempfile::tempdir().unwrap();
        let m = Manager::new(tmp.path().join("online"));
        let settings = Settings::default();
        let a = job("a");
        let b = job("b");
        let source = |id: &str| StreamSourceOwned::Magnet(format!("magnet:?xt=urn:btih:{}", id.repeat(40)));
        for (job, id) in [(&a, "a"), (&b, "a"), (&a, "b"), (&a, "c")] {
            let hash = m.attach_probe(&settings, job, source(id)).await.unwrap().unwrap();
            job.sources.lock().await.insert(
                id.into(),
                Held {
                    url: String::new(),
                    hash,
                    source: source(id),
                    index: None,
                    active: true,
                },
            );
        }
        let shared = a.sources.lock().await["a"].hash.clone();
        m.stop_sampling(&settings, &a, "a").await;
        m.stop_sampling(&settings, &a, "a").await;
        assert_eq!(m.probes.handles.lock().await[&shared].active, 1);
        m.stop_sampling(&settings, &b, "a").await;
        assert_eq!(m.probes.handles.lock().await[&shared].active, 0);
        m.resume_sample(&settings, &b, "a").await.unwrap();
        let loser = a.sources.lock().await["b"].hash.clone();
        let winner = a.sources.lock().await["c"].hash.clone();
        m.probes.handles.lock().await.get_mut(&loser).unwrap().sampling = Some((tmp.path().join("large"), CACHE_QUOTA));
        assert!(!m.cache_fits(None, Some((tmp.path().join("selected"), 100))).await);
        m.probes.jobs.lock().await.insert("a".into(), a.clone());
        assert_eq!(m.initial_estimate("a", Some("job"), 1, &a.key, 100).await, 0);
        assert_eq!(m.initial_estimate("b", Some("job"), 1, &a.key, 100).await, 100);
        assert_eq!(m.initial_estimate("a", Some("stale"), 1, &a.key, 100).await, 100);
        m.release_alternatives(&settings, "a", "job", 1, &a.key, &winner).await;
        assert!(m.cache_fits(None, Some((tmp.path().join("selected"), 100))).await);
        assert!(!m.probes.contains(&loser).await && m.probes.contains(&winner).await);
        assert_eq!(m.probes.handles.lock().await[&shared].active, 1);
        for job in [a, b] {
            for held in std::mem::take(&mut *job.sources.lock().await).into_values() {
                m.detach_probe(&settings, held).await;
            }
        }
        assert!(m.probes.paths().await.is_empty());
        m.shutdown().await;
    }

    #[test]
    fn live_ranking_keeps_testing_and_counts_earlier_progress_during_stalls() {
        let mut snap = Snapshot {
            probe_id: "x".into(),
            batch: 1,
            batches: 1,
            started: None,
            elapsed_secs: 0,
            done: false,
            items: ["a", "b", "c"]
                .map(|id| Item {
                    candidate_id: id.into(),
                    state: "testing",
                    ready: true,
                    ..Default::default()
                })
                .to_vec(),
        };
        for (item, bytes) in snap.items.iter_mut().zip([6_000, 24_000, 18_000]) {
            item.update_rate(bytes, Duration::from_secs(12), 48_000, Some(240.));
        }
        snap.rank(false);
        assert!(!snap.done && snap.items[0].recommended);
        assert_eq!(snap.items[0].candidate_id, "b");
        assert!(snap.items.iter().all(|i| i.state == "testing"));
        for (item, bytes) in snap.items.iter_mut().zip([24_000, 18_000, 12_000]) {
            item.update_rate(bytes, WINDOW, 48_000, Some(240.));
        }
        snap.rank(false);
        assert_eq!(snap.items.iter().map(|i| i.rate).collect::<Vec<_>>(), [1000, 750, 500]);
        assert_eq!(snap.items[0].margin, Some(5.));
        snap.items[2].update_rate(30_000, WINDOW, 48_000, Some(240.));
        for item in &mut snap.items {
            item.state = "measured";
        }
        snap.rank(true);
        assert_eq!(snap.items[0].candidate_id, "a");
        assert_eq!(snap.items.iter().filter(|item| item.recommended).count(), 1);
    }
    #[test]
    fn finish_selects_a_single_verified_winner_and_preserves_fallback_order() {
        let mut snap = Snapshot {
            probe_id: "request".into(),
            done: false,
            batch: 0,
            batches: 0,
            elapsed_secs: 0,
            started: None,
            items: vec![
                Item {
                    candidate_id: "old".into(),
                    state: "history",
                    recommended: true,
                    ready: true,
                    ..Default::default()
                },
                Item {
                    candidate_id: "slow".into(),
                    state: "measured",
                    rate: 20,
                    ..Default::default()
                },
                Item {
                    candidate_id: "fast".into(),
                    state: "measured",
                    rate: 80,
                    ..Default::default()
                },
                Item {
                    candidate_id: "pending".into(),
                    state: "connecting",
                    ..Default::default()
                },
                Item {
                    candidate_id: "unsupported".into(),
                    state: "measured",
                    rate: 200,
                    ready: true,
                    unsupported: true,
                    ..Default::default()
                },
            ],
        };
        snap.rank(true);
        assert!(snap.done);
        assert_eq!(snap.items[0].candidate_id, "fast");
        assert_eq!(snap.items.iter().filter(|item| item.recommended).count(), 1);
        assert_eq!(snap.items.iter().find(|item| item.candidate_id == "pending").unwrap().state, "skipped");
        assert_eq!(snap.items.last().unwrap().candidate_id, "unsupported");
    }
    #[test]
    fn trusted_single_can_use_the_published_episode_in_its_filename() {
        let mut meta = super::super::tests::meta(&[("Kusuriya no Hitorigoto - 49.mkv", 20 << 20)]);
        assert_eq!(probe_file(&meta, Some(1), Some(49)), Some(0));
        assert_eq!(probe_file(&meta, Some(1), None), None);
        assert_eq!(probe_file(&meta, Some(1), Some(48)), None);

        meta.files[0].path = "Kusuriya no Hitorigoto - 01.mkv".into();
        assert_eq!(probe_file(&meta, Some(1), Some(49)), Some(0));

        let meta = super::super::tests::meta(&[("Kusuriya - 49.mkv", 20 << 20), ("Kusuriya - 50.mkv", 20 << 20)]);
        assert_eq!(probe_file(&meta, Some(1), Some(49)), None);
    }
    #[test]
    fn startup_priorities_do_not_compete_with_read_ahead() {
        let meta = super::super::tests::meta(&[("video.mp4", 64 << 20)]);
        let file = &meta.files[0];
        let (urgent, deadlines) = transfer_plan(&meta, file, false);
        assert_eq!(urgent, [0, 1, 2, 3, 60, 61, 62, 63]);
        assert_eq!(deadlines, [300; 8]);
        let (next, times) = transfer_plan(&meta, file, true);
        assert!(next.starts_with(&urgent));
        assert_eq!(next[urgent.len()], 4);
        assert_eq!(times.len(), next.len());
    }

    #[test]
    fn warm_window_preserves_index_and_fills_from_start_without_crossing_file() {
        let mut meta = super::super::tests::meta(&[("video.mp4", 12 << 20), ("other.mp4", 20 << 20)]);
        meta.piece_length = 1 << 20;
        meta.num_pieces = 32;
        assert_eq!(warm_pieces(&meta, &meta.files[0]), vec![0, 1, 2, 3, 8, 9, 10, 11, 4, 5, 6, 7]);
    }

    #[test]
    fn probe_ranges_exclude_middle_and_deduplicate_short_files() {
        let mut meta = super::super::tests::meta(&[("video.mp4", 20 << 20)]);
        meta.piece_length = 1 << 20;
        meta.num_pieces = 20;
        assert_eq!(probe_pieces(&meta, &meta.files[0]), vec![0, 1, 2, 3, 16, 17, 18, 19]);
        meta.files[0].size = 5 << 20;
        assert_eq!(probe_pieces(&meta, &meta.files[0]), vec![0, 1, 2, 3, 4]);
    }
    #[test]
    fn no_default_ceiling_on_personal_library() {
        assert_eq!(concurrency(0, 14), 14);
        assert_eq!(concurrency(0, 0), 0);
        assert_eq!(concurrency(5, 14), 5);
    }
    #[test]
    fn parse_times() {
        assert_eq!(duration_seconds("00:23:40"), Some(1420.));
        assert_eq!(duration_seconds("24:00"), Some(1440.));
        assert_eq!(duration_seconds("00:00"), None);
        assert_eq!(duration_seconds("23:75"), None);
    }
}
