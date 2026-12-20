//! 逐集候选资源：查询一部番在全部启用资源站上的资源，挑出能解释为目标集的所有不同 BT 内容。
//!
//! - 下载偏好只用于推荐与排序，不把能确定是本集的版本从完整列表删掉
//! - 集号可疑（季内 / 绝对集号无法区分）的标为「需核对」，仍可由用户选择，不阻塞其他资源
//! - 结果按「番剧 + 来源配置 + 解析版本」缓存一段时间，同一番的并发请求合并；候选 ID 在快照内稳定，
//!   创建在线会话时服务端按 ID 重新取回候选，不信任客户端传来的地址

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::config::{Resolution, Settings, SubtitleLanguage};
use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::library::progress::{EpisodeKey, EpisodeKind};
use crate::providers::release_parser::PARSER_VERSION;
use crate::subscription::service::{FoundRelease, OnlineSearch, SourceReport, SubscriptionService};

/// 查询结果的缓存时长（从全部来源返回时算起）：选源面板反复打开、切集不重复请求资源站
const CACHE_TTL: Duration = Duration::from_secs(10 * 60);
/// 一次查询的总时限（各来源另有独立超时）；到时仍未返回的来源按失败处理
const SEARCH_TIMEOUT: Duration = Duration::from_secs(90);

/// 首次打开选源时最多等多久：到时先返回已查到的结果，其余来源在后台继续查，前端轮询补进列表。
/// 默认 3 秒，可通过 `ANINEST_ONLINE_SOURCE_TIMEOUT_SECS`（1..=60）调整以适应慢速网络或 NAS
fn first_wait() -> Duration {
    crate::subscription::service::online_source_wait()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MatchState {
    /// 单集，集号可信
    Single,
    /// 合集，覆盖本集；选择后按文件表确认要播的文件
    Batch,
    /// 集号可疑（季内集号与绝对集号碰撞、特别篇按标题推断）：显示原始标题，需用户核对
    NeedsReview,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// 本次结果快照内稳定的候选 ID
    pub id: String,
    pub title: String,
    pub group: Option<String>,
    pub episode: Option<i64>,
    pub ep_to: Option<i64>,
    pub is_batch: bool,
    pub resolution: Option<&'static str>,
    pub subtitle: Option<&'static str>,
    pub sub_format: Option<&'static str>,
    pub codec: Option<&'static str>,
    pub source: Option<&'static str>,
    pub version: i64,
    pub published_at: Option<String>,
    pub size: Option<i64>,
    pub site: Option<String>,
    pub also_on: Vec<String>,
    pub trusted: bool,
    pub match_state: MatchState,
    pub recommended: bool,
    /// 有 info hash（磁力或站点给出）；没有时选择后再解析种子
    pub has_hash: bool,
    /// 同一字幕组在这次查询里能找到的正篇集数，合并成连续区间（如 `[[1, 9]]`）
    pub group_episodes: Vec<[i64; 2]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CandidateStatus {
    /// 有可选资源
    Ok,
    /// 部分来源查询失败，结果可能不全
    Partial,
    /// 所有来源都失败
    AllFailed,
    /// 查询成功，但没有能解释为本集的资源
    Empty,
    /// 还没有可选资源，仍有来源在查询
    Searching,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateList {
    pub status: CandidateStatus,
    pub candidates: Vec<Candidate>,
    pub sources: Vec<SourceReport>,
    /// 结果快照的时间（Unix 秒）：界面据此显示「x 分钟前查询」并提供刷新
    pub fetched_at: i64,
    /// 还有来源在后台查询：界面继续轮询，把新查到的资源补进列表
    pub pending: bool,
}

/// 一次查询目前的进度；查询在后台运行，每返回一个来源更新一次
#[derive(Clone, Default)]
struct Progress {
    /// 最近一次更新的时间（Unix 秒）
    fetched_at: i64,
    search: Option<OnlineSearch>,
    /// 全部来源都已返回（或查询失败）
    done: Option<Instant>,
    error: Option<Arc<AppError>>,
}

/// 一部番正在进行或已完成的查询
struct Run {
    started: Instant,
    rx: watch::Receiver<Progress>,
    task: tokio::task::AbortHandle,
}

impl Run {
    /// 能否继续用：还在查，或已查完、没出错且未过期
    fn usable(&self) -> bool {
        let p = self.rx.borrow();
        match p.done {
            None => !self.task.is_finished(),
            Some(at) => p.error.is_none() && at.elapsed() < CACHE_TTL,
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type Slot = Arc<std::sync::Mutex<Option<Run>>>;

fn cache() -> &'static std::sync::Mutex<HashMap<String, Slot>> {
    static CACHE: OnceLock<std::sync::Mutex<HashMap<String, Slot>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// 缓存键：番剧、启用的来源配置与解析器版本（换了资源站或升级解析器后不用旧结果）
fn cache_key(settings: &Settings, anime_id: i64, custom_feed: Option<&str>) -> String {
    let mut h = Sha256::new();
    for s in settings.subscription.sites.iter().filter(|s| s.enabled) {
        h.update(s.id.as_bytes());
        h.update(s.url.as_bytes());
        h.update([0]);
    }
    h.update(custom_feed.unwrap_or_default().as_bytes());
    let digest: String = h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("{anime_id}:{PARSER_VERSION}:{digest}")
}

/// 等到什么程度再返回
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// 查询开始后最多等 `first_wait()`，之后有什么返回什么（还在查的来源标为查询中）
    First,
    /// 等全部来源返回
    Complete,
}

/// 在后台开始一次查询
fn start(host: &Host, settings: Settings, anime_id: i64) -> Run {
    let (tx, rx) = watch::channel(Progress::default());
    let host = host.clone();
    let task = tokio::spawn(async move {
        let svc = SubscriptionService::live(&host);
        let mut publish = |search: &OnlineSearch| {
            tx.send_modify(|p| {
                p.fetched_at = chrono::Utc::now().timestamp();
                p.search = Some(search.clone());
            });
        };
        let run = svc.online_search(&host.custom_rss, &host.sites, &host.bangumi, &settings, anime_id, &mut publish);
        let result = tokio::select! {
            r = tokio::time::timeout(SEARCH_TIMEOUT, run) => r,
            () = host.cancel_token().cancelled() => return,
        };
        tx.send_modify(|p| {
            p.fetched_at = chrono::Utc::now().timestamp();
            p.done = Some(Instant::now());
            match result {
                Ok(Ok(search)) => p.search = Some(search),
                Ok(Err(e)) => p.error = Some(Arc::new(e)),
                // 总时限到了：已返回的结果照用，没返回的来源按失败处理
                Err(_) => match p.search.as_mut() {
                    Some(search) => {
                        search.pending = false;
                        for s in search.sources.iter_mut().filter(|s| s.pending) {
                            s.pending = false;
                        }
                    }
                    None => p.error = Some(Arc::new(AppError::Network("查询资源超时，请稍后重试".into()))),
                },
            }
        });
    });
    Run {
        started: Instant::now(),
        rx,
        task: task.abort_handle(),
    }
}

/// 取一部番的查询结果。查询在后台运行，同一番的请求共用：
/// 首次请求最多等 `first_wait()`，之后的请求（前端轮询）直接返回当前进度；`refresh` 放弃旧结果重新查
async fn snapshot(host: &Host, anime_id: i64, refresh: bool, wait: Wait) -> AppResult<(i64, OnlineSearch)> {
    let settings = host.settings.read().await.clone();
    let custom: Option<(Option<String>,)> = sqlx::query_as("SELECT custom_feed_url FROM subscription WHERE anime_id = ? AND draft = 0")
        .bind(anime_id)
        .fetch_optional(&host.db)
        .await?;
    let key = cache_key(&settings, anime_id, custom.and_then(|c| c.0).as_deref());
    let slot = cache().lock().unwrap_or_else(|p| p.into_inner()).entry(key).or_default().clone();
    let mut refresh = refresh;
    // 等待中的查询被刷新替换时，改跟新的那次
    for _ in 0..3 {
        let (started, mut rx) = {
            let mut guard = slot.lock().unwrap_or_else(|p| p.into_inner());
            if refresh || !guard.as_ref().is_some_and(Run::usable) {
                *guard = Some(start(host, settings.clone(), anime_id));
            }
            let run = guard.as_ref().expect("刚放入查询");
            (run.started, run.rx.clone())
        };
        refresh = false;
        let limit = started + first_wait();
        loop {
            {
                let p = rx.borrow_and_update();
                if p.done.is_some() {
                    if let Some(e) = &p.error {
                        return Err(e.replicate());
                    }
                    if let Some(search) = &p.search {
                        return Ok((p.fetched_at, search.clone()));
                    }
                }
                if wait == Wait::First
                    && Instant::now() >= limit
                    && let Some(search) = &p.search
                {
                    return Ok((p.fetched_at, search.clone()));
                }
            }
            let changed = match wait {
                Wait::First if Instant::now() < limit => match tokio::time::timeout_at(limit.into(), rx.changed()).await {
                    Ok(r) => r,
                    Err(_) => continue,
                },
                _ => rx.changed().await,
            };
            if changed.is_err() {
                break;
            }
        }
    }
    Err(AppError::Network("查询资源失败，请稍后重试".into()))
}

/// 查询一集的候选资源：首次最多等 `first_wait()`，未返回的来源在后台继续查（`pending`），再次调用取最新进度
pub async fn episode_candidates(host: &Host, anime_id: i64, key: &EpisodeKey, refresh: bool) -> AppResult<CandidateList> {
    candidates_with(host, anime_id, key, refresh, Wait::First).await
}

/// 查询一集的候选资源，等全部来源返回（测速按完整列表挑选）
pub async fn episode_candidates_complete(host: &Host, anime_id: i64, key: &EpisodeKey) -> AppResult<CandidateList> {
    candidates_with(host, anime_id, key, false, Wait::Complete).await
}

async fn candidates_with(host: &Host, anime_id: i64, key: &EpisodeKey, refresh: bool, wait: Wait) -> AppResult<CandidateList> {
    let (fetched_at, search) = snapshot(host, anime_id, refresh, wait).await?;
    let settings = host.settings.read().await.clone();
    let mut candidates: Vec<Candidate> = search
        .releases
        .iter()
        .filter_map(|r| match_state(r, key).map(|m| to_candidate(anime_id, r, m)))
        .collect();
    let coverage = group_coverage(&search.releases);
    for c in &mut candidates {
        if let Some(ranges) = c.group.as_deref().and_then(|g| coverage.get(&group_key(g))) {
            c.group_episodes.clone_from(ranges);
        }
    }
    rank(&mut candidates, &settings);
    let any_ok = search.sources.iter().any(|s| s.ok);
    let all_ok = search.sources.iter().all(|s| s.ok);
    let any_failed = search.sources.iter().any(|s| !s.ok && !s.pending);
    // 只看资源来源：来源都已返回、只剩 Bangumi 章节在查时照常给出结论，`pending` 仍让界面继续取更新
    let status = if search.sources.iter().any(|s| s.pending) {
        if candidates.is_empty() {
            CandidateStatus::Searching
        } else if any_failed {
            CandidateStatus::Partial
        } else {
            CandidateStatus::Ok
        }
    } else if !any_ok {
        CandidateStatus::AllFailed
    } else if candidates.is_empty() {
        if all_ok { CandidateStatus::Empty } else { CandidateStatus::Partial }
    } else if all_ok {
        CandidateStatus::Ok
    } else {
        CandidateStatus::Partial
    };
    Ok(CandidateList {
        status,
        candidates,
        sources: search.sources,
        fetched_at,
        pending: search.pending,
    })
}

/// 创建在线会话前按候选 ID 取回资源（服务端二次验证：候选必须属于当前宿主上这部番这一集的查询结果）
pub async fn resolve(host: &Host, anime_id: i64, key: &EpisodeKey, candidate_id: &str) -> AppResult<FoundRelease> {
    // 先看当前结果（可能还在查）；没有就等全部来源返回再找；仍没有再重新查一次
    for (refresh, wait) in [(false, Wait::First), (false, Wait::Complete), (true, Wait::Complete)] {
        let (_, search) = snapshot(host, anime_id, refresh, wait).await?;
        if let Some(r) = search
            .releases
            .into_iter()
            .find(|r| match_state(r, key).is_some() && candidate_id_of(anime_id, r) == candidate_id)
        {
            return Ok(r);
        }
    }
    Err(AppError::conflict_t("candidateGone", "这个资源已不在最新的查询结果里，请重新选择"))
}

fn candidate_id_of(anime_id: i64, r: &FoundRelease) -> String {
    let mut h = Sha256::new();
    h.update(anime_id.to_le_bytes());
    match &r.info_hash {
        Some(hash) => h.update(hash.as_bytes()),
        None => {
            h.update(r.site.as_deref().unwrap_or_default().as_bytes());
            h.update([0]);
            h.update(r.guid.as_bytes());
        }
    }
    let d = h.finalize();
    d.iter().take(12).map(|b| format!("{b:02x}")).collect()
}

/// 这条资源能不能解释为目标集，以及可信程度
pub fn match_state(r: &FoundRelease, key: &EpisodeKey) -> Option<MatchState> {
    static SPECIAL: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)(?:^|[^a-z0-9])(?:SP|OVA|OAD)[ _-]*([0-9]+(?:\.[0-9]+)?)").unwrap());
    match key.kind {
        EpisodeKind::Ep => {
            let Some(n) = key.main_episode() else {
                // 资源库解析器只存整数。小数集仅接受完整的集号标记，不从版本号、音轨或 SP 猜测。
                static FRACTION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                    regex::Regex::new(r"(?ix)(?:^|[\s\[【(（_-])(?:(?:s\d+)?e(?:p)?\s*|第\s*)?(\d+\.\d+)(?:v\d+)?(?:$|[\s\]】)）_集話话-]|\.(?:mkv|mp4|webm)$)")
                        .unwrap()
                });
                let hit = FRACTION.captures_iter(&r.title).any(|m| {
                    m[1].parse::<f64>().ok() == Some(key.as_number())
                        && !SPECIAL
                            .captures_iter(&r.title)
                            .any(|sp| sp.get(1).map(|v| v.start()) == m.get(1).map(|v| v.start()))
                });
                return hit.then_some(MatchState::NeedsReview);
            };
            let covers = |from: Option<i64>, to: Option<i64>| from.is_some_and(|a| a <= n && to.unwrap_or(a) >= n);
            if r.episode_pending {
                // 两种解释之一是本集：显示出来让用户核对
                return (covers(r.episode, r.ep_to) || covers(r.alternate_episode, r.alternate_ep_to)).then_some(MatchState::NeedsReview);
            }
            if !covers(r.episode, r.ep_to) {
                return None;
            }
            if r.is_batch || r.ep_to.is_some_and(|t| t != r.episode.unwrap_or(t)) {
                Some(MatchState::Batch)
            } else if r.trusted {
                Some(MatchState::Single)
            } else {
                // 关键字搜索得到、番名未完全确认
                Some(MatchState::NeedsReview)
            }
        }
        // 特别篇的编号解析器不区分：按标题里的 SP / OVA 编号推断，一律需核对
        EpisodeKind::Sp => {
            let hit = SPECIAL.captures_iter(&r.title).any(|m| m[1].parse::<f64>().ok() == Some(key.as_number()));
            hit.then_some(MatchState::NeedsReview)
        }
    }
}

fn to_candidate(anime_id: i64, r: &FoundRelease, m: MatchState) -> Candidate {
    Candidate {
        id: candidate_id_of(anime_id, r),
        title: r.title.clone(),
        group: r.group.clone(),
        episode: r.episode,
        ep_to: r.ep_to,
        is_batch: r.is_batch,
        resolution: r.resolution,
        subtitle: r.subtitle,
        sub_format: r.sub_format,
        codec: r.codec,
        source: r.source,
        version: r.version,
        published_at: r.published_at.clone(),
        size: r.size,
        site: r.site.clone(),
        also_on: r.also_on.clone(),
        trusted: r.trusted,
        match_state: m,
        recommended: false,
        has_hash: r.info_hash.is_some(),
        group_episodes: Vec::new(),
    }
}

/// 字幕组名比较时忽略大小写与首尾空白，与前端的同组判断一致
fn group_key(group: &str) -> String {
    group.trim().to_lowercase()
}

/// 按字幕组汇总这次查询里能确认的正篇集数：只算番名已确认、集号无歧义的资源，合集按范围计入
fn group_coverage(releases: &[FoundRelease]) -> HashMap<String, Vec<[i64; 2]>> {
    let mut spans: HashMap<String, Vec<[i64; 2]>> = HashMap::new();
    for r in releases.iter().filter(|r| r.trusted && !r.episode_pending) {
        let (Some(group), Some(from)) = (r.group.as_deref().map(group_key).filter(|g| !g.is_empty()), r.episode) else {
            continue;
        };
        let to = r.ep_to.unwrap_or(from);
        if from >= 0 && to >= from {
            spans.entry(group).or_default().push([from, to]);
        }
    }
    for list in spans.values_mut() {
        list.sort_unstable();
        let mut merged: Vec<[i64; 2]> = Vec::with_capacity(list.len());
        for &[a, b] in list.iter() {
            match merged.last_mut() {
                Some(last) if a <= last[1] + 1 => last[1] = last[1].max(b),
                _ => merged.push([a, b]),
            }
        }
        *list = merged;
    }
    spans
}

/// 稳定排序：可信、单集、接近偏好（清晰度、字幕语言）、版本新、发布时间新；第一条标为推荐
fn rank(list: &mut [Candidate], settings: &Settings) {
    let pref = &settings.subscription;
    let res_score = |c: &Candidate| -> i32 {
        let want = match pref.preferred_resolution {
            Resolution::P2160 => Some("2160p"),
            Resolution::P1080 => Some("1080p"),
            Resolution::P720 => Some("720p"),
            Resolution::Any => None,
        };
        match (want, c.resolution) {
            (None, _) => 0,
            (Some(w), Some(r)) if w == r => 0,
            (Some(_), Some(_)) => 1,
            (Some(_), None) => 2,
        }
    };
    let sub_score = |c: &Candidate| -> i32 {
        let want = match pref.subtitle_language {
            SubtitleLanguage::ZhHans => Some("zh-Hans"),
            SubtitleLanguage::ZhHant => Some("zh-Hant"),
            SubtitleLanguage::Any => None,
        };
        match (want, c.subtitle) {
            (None, _) => 0,
            (Some(w), Some(s)) if s.contains(w.trim_start_matches("zh-")) || s == w => 0,
            (Some(_), Some(_)) => 1,
            (Some(_), None) => 2,
        }
    };
    let state = |c: &Candidate| match c.match_state {
        MatchState::Single => 0,
        MatchState::Batch => 1,
        MatchState::NeedsReview => 2,
    };
    list.sort_by(|a, b| {
        state(a)
            .cmp(&state(b))
            .then(res_score(a).cmp(&res_score(b)))
            .then(sub_score(a).cmp(&sub_score(b)))
            .then(b.version.cmp(&a.version))
            .then(b.published_at.cmp(&a.published_at))
            .then(a.id.cmp(&b.id))
    });
    if let Some(first) = list.first_mut().filter(|c| c.match_state != MatchState::NeedsReview) {
        first.recommended = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_coverage_merges_episodes_and_batches_per_group() {
        let grp = |g: &str, mut r: FoundRelease| {
            r.group = Some(g.into());
            r
        };
        let mut untrusted = grp("A", release("u", Some(20), None, false, false, None));
        untrusted.trusted = false;
        let releases = vec![
            grp("Sub", release("1", Some(1), None, false, false, None)),
            grp(" sub ", release("2", Some(2), None, false, false, None)),
            grp("SUB", release("3", Some(5), Some(7), true, false, None)),
            grp("Sub", release("4", Some(3), None, false, false, None)),
            grp("Sub", release("5", Some(9), None, false, false, None)),
            grp("A", release("p", Some(4), None, false, true, None)),
            untrusted,
            release("nogroup", Some(1), None, false, false, None),
        ];
        let map = group_coverage(&releases);
        assert_eq!(map.get("sub"), Some(&vec![[1, 3], [5, 7], [9, 9]]));
        assert!(!map.contains_key("a"), "待核对与番名未确认的资源不计入");
        assert_eq!(map.len(), 1);
    }

    fn release(title: &str, ep: Option<i64>, to: Option<i64>, batch: bool, pending: bool, hash: Option<&str>) -> FoundRelease {
        FoundRelease {
            guid: title.into(),
            title: title.into(),
            torrent_url: "magnet:?xt=urn:btih:x".into(),
            seeds: None,
            leechers: None,
            info_hash: hash.map(str::to_owned),
            size: None,
            published_at: None,
            site: Some("s".into()),
            also_on: Vec::new(),
            trusted: true,
            group: None,
            episode: ep,
            ep_to: to,
            resolution: Some("1080p"),
            subtitle: Some("zh-Hans"),
            is_batch: batch,
            sub_format: None,
            codec: None,
            source: None,
            version: 1,
            alternate_episode: if pending { Some(14) } else { None },
            alternate_ep_to: None,
            episode_pending: pending,
        }
    }

    #[test]
    fn matches_singles_batches_and_ambiguous_numbers() {
        let k = EpisodeKey::main(2);
        assert_eq!(match_state(&release("a", Some(2), None, false, false, None), &k), Some(MatchState::Single));
        assert_eq!(match_state(&release("b", Some(1), Some(12), true, false, None), &k), Some(MatchState::Batch));
        assert_eq!(
            match_state(&release("c", Some(3), Some(12), true, false, None), &k),
            None,
            "不覆盖本集的合集排除"
        );
        assert_eq!(match_state(&release("d", Some(3), None, false, false, None), &k), None);
        // 季内第 2 集与绝对第 14 集无法区分
        assert_eq!(match_state(&release("e", Some(2), None, false, true, None), &k), Some(MatchState::NeedsReview));
        assert_eq!(
            match_state(&release("e", Some(2), None, false, true, None), &EpisodeKey::main(14)),
            Some(MatchState::NeedsReview)
        );
        let mut untrusted = release("f", Some(2), None, false, false, None);
        untrusted.trusted = false;
        assert_eq!(match_state(&untrusted, &k), Some(MatchState::NeedsReview));
    }

    #[test]
    fn fractional_candidates_require_the_exact_episode() {
        let key = EpisodeKey::parse("ep:12.5").unwrap();
        let matches = |title| match_state(&release(title, None, None, false, false, None), &key);
        for title in ["Show - 12.5 [1080p].mp4", "Show [012.50v2]", "Show 第12.5话", "Show S02E12.5.mkv"] {
            assert_eq!(matches(title), Some(MatchState::NeedsReview), "{title}");
        }
        for title in [
            "Show - 12",
            "Show 112.5",
            "Show [12.51]",
            "Show SP12.5",
            "Show SP 12.5",
            "Show v12.5",
            "Show 12.5GB",
        ] {
            assert_eq!(matches(title), None, "{title}");
        }
    }

    #[test]
    fn specials_match_by_title_and_need_review() {
        let sp = EpisodeKey::new(EpisodeKind::Sp, 1.0);
        assert_eq!(
            match_state(&release("[Grp] Show SP01 [1080p]", None, None, false, false, None), &sp),
            Some(MatchState::NeedsReview)
        );
        assert_eq!(match_state(&release("[Grp] Show - 01 [1080p]", Some(1), None, false, false, None), &sp), None);
    }

    #[test]
    fn same_name_different_hash_stay_apart_and_ranking_is_stable() {
        let a = to_candidate(1, &release("x", Some(2), None, false, false, Some("aa")), MatchState::Single);
        let b = to_candidate(1, &release("x", Some(2), None, false, false, Some("bb")), MatchState::Single);
        assert_ne!(a.id, b.id);
        let mut batch = to_candidate(1, &release("p", Some(1), Some(12), true, false, Some("cc")), MatchState::Batch);
        batch.resolution = Some("1080p");
        let mut list = vec![batch, b.clone(), a.clone()];
        rank(&mut list, &Settings::default());
        assert_eq!(list[2].match_state, MatchState::Batch, "单集排在合集前");
        assert!(list[0].recommended && !list[1].recommended);
        let mut again = vec![a, b];
        rank(&mut again, &Settings::default());
        assert_eq!(again[0].id, list[0].id, "排序稳定");
    }
    #[tokio::test]
    async fn first_lookup_returns_early_and_keeps_searching_in_background() {
        use crate::providers::sites::{Site, SiteKind};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let tmp = tempfile::tempdir().unwrap();
        let h = crate::commands::subscription::tests::host(tmp.path()).await;
        let anime_id = 990_001;
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (?, 'Fixture', 'Fixture')")
            .bind(anime_id)
            .execute(&h.db)
            .await
            .unwrap();
        let fast = TcpListener::bind("127.0.0.1:0").await.unwrap();
        // 接受连接但不应答：一直没返回的站点；记下连接数判断是否重新查询
        let slow = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site = |id: &str, listener: &TcpListener| Site {
            id: id.into(),
            name: id.into(),
            kind: SiteKind::Search,
            url: format!("http://{}/rss/search/{{keyword}}", listener.local_addr().unwrap()),
            original_name: false,
            enabled: true,
        };
        h.settings.write().await.subscription.sites = vec![site("stalled", &slow), site("quick", &fast)];
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = fast.accept().await {
                // 先读完请求再应答：Windows 上未读请求就关闭连接会发 RST，客户端收不到响应
                let _ = tokio::io::AsyncReadExt::read(&mut stream, &mut [0; 4096]).await;
                let rss = r#"<rss><channel><item><title>Fixture - 01</title><enclosure url="https://example.org/1.torrent" type="application/x-bittorrent"/></item></channel></rss>"#;
                let response = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{rss}", rss.len());
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        let stalled = Arc::new(AtomicUsize::new(0));
        let count = stalled.clone();
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((stream, _)) = slow.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                held.push(stream);
            }
        });
        let key = EpisodeKey::main(1);

        let t = Instant::now();
        let list = episode_candidates(&h, anime_id, &key, false).await.unwrap();
        assert!(t.elapsed() < first_wait() + Duration::from_secs(2), "到时先返回，不等卡住的站点");
        assert!(list.pending);
        let report = |l: &CandidateList, id: &str| l.sources.iter().find(|s| s.site.as_deref() == Some(id)).cloned().unwrap();
        assert!(report(&list, "quick").ok);
        assert!(report(&list, "stalled").pending && !report(&list, "stalled").ok);
        assert_ne!(list.status, CandidateStatus::AllFailed, "还在查的来源不算失败");
        let requests = stalled.load(Ordering::SeqCst);
        assert!(requests > 0);

        // 轮询直接返回当前进度，不重新请求资源站
        let t = Instant::now();
        let again = episode_candidates(&h, anime_id, &key, false).await.unwrap();
        assert!(t.elapsed() < Duration::from_millis(500));
        assert!(again.pending);
        assert_eq!(stalled.load(Ordering::SeqCst), requests);

        // 刷新放弃旧查询重新查
        let _ = episode_candidates(&h, anime_id, &key, true).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(stalled.load(Ordering::SeqCst) > requests);
    }

    #[test]
    fn special_episode_number_matches_exactly() {
        let k = EpisodeKey::parse("sp:1").unwrap();
        assert_eq!(match_state(&release("Show SP10", None, None, false, false, None), &k), None);
    }
    #[cfg(aninest_lt)]
    #[tokio::test]
    async fn repeat_create_returns_same_lease() {
        use crate::online::stream::StreamSourceOwned;
        let tmp = tempfile::tempdir().unwrap();
        let h = crate::commands::subscription::tests::host(tmp.path()).await;
        let r = release("Show 1", Some(1), None, false, false, None);
        let k = EpisodeKey::main(1);
        let create = || {
            h.online.create(
                &h,
                "local:client",
                "retry",
                1,
                &k,
                &r,
                StreamSourceOwned::Magnet(format!("magnet:?xt=urn:btih:{}", "1".repeat(40))),
                None,
            )
        };
        let v = create().await.unwrap();
        let result = tokio::time::timeout(Duration::from_millis(500), create()).await;
        h.online.shutdown().await;
        assert_eq!(result.expect("retry timeout").unwrap().playback_id, v.playback_id);
    }

    #[cfg(aninest_lt)]
    #[tokio::test]
    async fn oversized_single_release_is_rejected() {
        use crate::online::stream::{CACHE_QUOTA, StreamSourceOwned};
        let tmp = tempfile::tempdir().unwrap();
        let h = crate::commands::subscription::tests::host(tmp.path()).await;
        let mut r = release("Show 1", Some(1), None, false, false, None);
        r.size = Some((CACHE_QUOTA + 1) as i64);
        let result = h
            .online
            .create(
                &h,
                "local:client",
                "quota",
                1,
                &EpisodeKey::main(1),
                &r,
                StreamSourceOwned::Magnet(format!("magnet:?xt=urn:btih:{}", "2".repeat(40))),
                None,
            )
            .await;
        h.online.shutdown().await;
        assert!(result.is_err());
    }
}
