//! 追番：订阅的增删改查、资源刷新与自动选集。

use std::collections::{BTreeSet, HashMap, HashSet};

use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use tokio::time::{Instant, timeout_at};

use chrono::{Datelike, Duration, NaiveDate, Utc};

use super::groups::{self, GroupSummary};
use super::matching::{TitleMatch, has_season_marker, movie_alias, normalize, same_series, strip_season, title_matches};
use super::numbering::Numbering;
use super::rules::{self, Candidate, Chosen, Prefs};
use crate::config::{Resolution, Settings, SubtitleLanguage};
use crate::core::{AppError, AppResult};
use crate::models::anime::{AnimeDetail, AnimeSummary, Episode};
use crate::providers::bangumi::{Bangumi, direct_offset};
use crate::providers::page_site::PageSite;
use crate::providers::release_parser::{PARSER_VERSION, pack_marked, parse_title};
use crate::providers::rss::FeedItem;
use crate::providers::sites::{Site, SiteKind, SiteSearch};
use crate::providers::source::{CustomRss, FeedLocator, SourceProvider, validate_feed_url};

#[derive(Debug, Clone, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    pub id: i64,
    pub anime_id: i64,
    pub status: String,
    pub feed_url: Option<String>,
    pub custom_feed_url: Option<String>,
    pub keyword: String,
    pub group_name: Option<String>,
    pub resolution: Option<String>,
    pub subtitle: Option<String>,
    pub include_words: String,
    pub exclude_words: String,
    pub created_at: String,
    pub last_checked_at: Option<String>,
    pub last_error: Option<String>,
    /// 需要用户留意的提示（不是错误），例如来源未确认
    pub last_notice: Option<String>,
    /// 手动集数偏移；None 表示自动
    pub episode_offset: Option<i64>,
    /// 根据 Bangumi 章节自动推算的偏移（续作按绝对集数发布时）
    pub auto_offset: Option<i64>,
    #[serde(skip)]
    pub legacy_auto_offset: i64,
    pub offset_source: Option<String>,
    #[serde(skip)]
    pub offset_unresolved: bool,
    /// 从第几集开始追：之前的集不自动下载；None 为全部
    pub start_episode: Option<i64>,
    /// 跳过的集（如「3,7-9」），不自动下载
    pub skipped_episodes: String,
    /// 包含词满足任一即可
    pub include_any: bool,
    /// 归档时刻（UTC，SQLite 时间格式）；归档的订阅同时暂停
    pub archived_at: Option<String>,
    /// 指定的版本（见 [`rules::VersionPin::key`]）；为空表示不限定
    pub pinned_version: Option<String>,
    /// 草稿：指定字幕组模式下追番前的预览，确认后才转正
    #[serde(skip)]
    pub draft: bool,
    /// 追番后在弹窗里接受的降级档位（逗号分隔，见 [`rules::downgrade_tier`]），追加在降级顺序末尾
    pub accepted_downgrade: String,
    /// 下载范围已确认；在线模式一键追番的长番为 false，确认前不自动下载
    #[sqlx(default)]
    pub range_confirmed: bool,
    /// 从账号同步来、还没确认在这台设备上下载：不自动下载，手动选的版本不受限
    #[sqlx(default)]
    pub download_hold: bool,
    /// 确认下载时选了「只下没看过的」而略过的集，只属于这台设备
    #[sqlx(default)]
    pub local_skipped: String,
}

impl Subscription {
    /// 在线点播查询用的临时订阅（不入库，id 为 0）
    pub fn transient(anime_id: i64, keyword: &str) -> Self {
        Self {
            id: 0,
            anime_id,
            status: "active".into(),
            feed_url: None,
            custom_feed_url: None,
            keyword: keyword.to_owned(),
            group_name: None,
            resolution: None,
            subtitle: None,
            include_words: String::new(),
            exclude_words: String::new(),
            created_at: String::new(),
            last_checked_at: None,
            last_error: None,
            last_notice: None,
            episode_offset: None,
            auto_offset: None,
            legacy_auto_offset: 0,
            offset_source: None,
            offset_unresolved: false,
            start_episode: None,
            skipped_episodes: String::new(),
            include_any: false,
            archived_at: None,
            pinned_version: None,
            draft: false,
            accepted_downgrade: String::new(),
            range_confirmed: true,
            download_hold: false,
            local_skipped: String::new(),
        }
    }

    /// 实际生效的集数偏移：手动值优先，否则为自动推算值
    pub fn effective_offset(&self) -> Option<i64> {
        self.episode_offset.or(self.auto_offset)
    }

    fn needs_offset(&self, names: &[&str]) -> bool {
        self.offset_unresolved || self.legacy_auto_offset > 0 || names.iter().any(|n| has_season_marker(n))
    }

    fn numbering(&self, eps: Option<i64>, names: &[&str]) -> Numbering {
        Numbering::for_subject(self.effective_offset(), eps, self.auto_offset == Some(0), names)
    }

    /// 接受的降级档位（忽略无法识别的旧值）
    pub fn downgrade_tiers(&self) -> Vec<&'static str> {
        self.accepted_downgrade.split(',').filter_map(|t| rules::downgrade_tier(t.trim())).collect()
    }

    /// 跳过的集：用户跳过的，加上这台设备略过的
    fn skipped_set(&self) -> std::collections::BTreeSet<i64> {
        let mut set = episode_set(&self.skipped_episodes).unwrap_or_default();
        set.extend(episode_set(&self.local_skipped).unwrap_or_default());
        set
    }

    /// 不追的集，按范围给出（连续的合并，单集 from == to），用于自动选集时视同已有
    pub(super) fn skipped_ranges(&self) -> Vec<(i64, i64)> {
        let mut out: Vec<(i64, i64)> = self.start_episode.filter(|s| *s > 1).map(|s| (1, s - 1)).into_iter().collect();
        let mut runs: Vec<(i64, i64)> = Vec::new();
        for e in self.skipped_set() {
            match runs.last_mut() {
                Some(last) if last.1 + 1 == e => last.1 = e,
                _ => runs.push((e, e)),
            }
        }
        out.extend(runs);
        out
    }
}

/// 解析逗号分隔的降级档位，去重并保持顺序
pub(crate) fn parse_tiers(s: &str) -> AppResult<Vec<&'static str>> {
    let mut out = Vec::new();
    for t in s.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        let tier = rules::downgrade_tier(t).ok_or_else(|| AppError::validation("acceptedDowngrade", format!("「{t}」不是有效的降级档位")))?;
        if !out.contains(&tier) {
            out.push(tier);
        }
    }
    Ok(out)
}

pub(crate) fn join_tiers(tiers: &[&str]) -> String {
    tiers.join(",")
}

/// 集号上限：与集数偏移上限一致，防止误填的大范围
pub(crate) const MAX_EPISODE: i64 = 3000;

/// 解析「3, 7-9」形式的集号列表
pub fn episode_set(s: &str) -> Result<std::collections::BTreeSet<i64>, String> {
    let mut out = std::collections::BTreeSet::new();
    for part in s.split([',', '，', ' ', '、', '\n']).map(str::trim).filter(|p| !p.is_empty()) {
        let num = |t: &str| {
            t.trim()
                .parse::<i64>()
                .ok()
                .filter(|n| (1..=MAX_EPISODE).contains(n))
                .ok_or_else(|| format!("「{part}」不是有效的集号"))
        };
        match part.split_once(['-', '~', '～']) {
            Some((a, b)) => {
                let (a, b) = (num(a)?, num(b)?);
                if a > b {
                    return Err(format!("「{part}」起止颠倒"));
                }
                out.extend(a..=b);
            }
            None => {
                out.insert(num(part)?);
            }
        }
    }
    Ok(out)
}

/// 集号列表写回「3,7-9」形式（连续的合并为范围）
pub fn format_episode_set(set: &std::collections::BTreeSet<i64>) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut iter = set.iter().copied().peekable();
    while let Some(start) = iter.next() {
        let mut end = start;
        while iter.peek() == Some(&(end + 1)) {
            end = iter.next().unwrap_or(end);
        }
        parts.push(if start == end { start.to_string() } else { format!("{start}-{end}") });
    }
    parts.join(",")
}

/// 追番时选的下载范围：第 `start` 集起；`end` 为空表示一直追到最新，否则只下到第 `end` 集
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeRange {
    pub start: i64,
    pub end: Option<i64>,
}

impl EpisodeRange {
    fn for_follow(range: Option<Self>, episodes: Option<i64>, require: bool) -> AppResult<(Option<i64>, String)> {
        match range {
            Some(range) => range.to_fields(),
            None if require && episodes.is_some_and(|n| n > 25) => Err(AppError::validation_t("range", "episodeRangeRequired", &[], "请先为长番选择下载范围")),
            None => Ok((None, String::new())),
        }
    }

    pub fn validate(self) -> AppResult<()> {
        let valid = |n: i64| (1..=MAX_EPISODE).contains(&n);
        if !valid(self.start) || self.end.is_some_and(|e| !valid(e) || e < self.start) {
            return Err(AppError::validation("range", "下载范围无效"));
        }
        Ok(())
    }

    /// 换算成起始集与跳过的集：`end` 之后的集一直跳过到集号上限（总集数日后上调也不会多下）
    pub fn to_fields(self) -> AppResult<(Option<i64>, String)> {
        self.validate()?;
        let skipped = match self.end {
            Some(end) if end < MAX_EPISODE => format_episode_set(&(end + 1..=MAX_EPISODE).collect()),
            _ => String::new(),
        };
        Ok(((self.start > 1).then_some(self.start), skipped))
    }
}

/// 播出多久仍没有选到版本才算缺集：字幕组通常一天内发布
pub const MISSING_GRACE: Duration = Duration::days(2);

/// 到 `at` 为止已播出几集：已完结为总集数；有精确放送周期时按周期，否则按开播日每周一集推算。
/// 不知道开播日时为 None；总集数已知时不超过总集数
pub fn aired_count(anime: &AnimeSummary, at: chrono::DateTime<Utc>) -> Option<i64> {
    let ended = anime.airing.as_ref().and_then(|a| a.end);
    if is_completed(anime.air_date.as_deref(), anime.eps, ended, at) {
        return anime.eps.filter(|e| *e > 0);
    }
    const WEEK: i64 = 7 * 86_400;
    let n = match anime.airing.as_ref().filter(|a| a.weekly) {
        Some(a) => {
            let elapsed = at.timestamp() - a.start;
            if elapsed < 0 { 0 } else { elapsed / WEEK + 1 }
        }
        None => {
            let date = NaiveDate::parse_from_str(anime.air_date.as_deref()?, "%Y-%m-%d").ok()?;
            let days = (at.date_naive() - date).num_days();
            if days < 0 { 0 } else { days / 7 + 1 }
        }
    };
    Some(anime.eps.filter(|e| *e > 0).map_or(n, |e| n.min(e)))
}

/// 缺集：起始集到 `aired` 之间、没有跳过、既没选到版本也不在媒体库里的集
pub fn missing_episodes(sub: &Subscription, aired: i64, have: &std::collections::BTreeSet<i64>) -> Vec<i64> {
    let skipped = sub.skipped_set();
    (sub.start_episode.unwrap_or(1).max(1)..=aired)
        .filter(|e| !have.contains(e) && !skipped.contains(e))
        .collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionView {
    #[serde(flatten)]
    pub subscription: Subscription,
    pub anime: AnimeSummary,
    pub release_count: i64,
    pub selected_episodes: Vec<i64>,
    /// 媒体库里已有的集
    pub downloaded_episodes: Vec<i64>,
    /// 已看完的集数
    pub watched_count: i64,
    /// 最近一次保存剧集进度的时间（本地与在线播放合并）：只有在线进度的追番也能出现在「继续观看」
    pub last_watched_at: Option<String>,
    /// 已播出的集数（推算，列表接口填）
    pub aired_episodes: Option<i64>,
    /// 播出超过 [`MISSING_GRACE`] 仍没有选到版本的集（列表接口填；暂停、归档的订阅为空）
    pub missing_episodes: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseView {
    pub id: i64,
    pub title: String,
    pub group_name: Option<String>,
    pub episode: Option<i64>,
    pub resolution: Option<String>,
    pub subtitle: Option<String>,
    pub size: Option<i64>,
    pub published_at: Option<String>,
    pub status: String,
    pub is_batch: bool,
    /// 合集的结束集
    pub ep_to: Option<i64>,
    pub sub_format: Option<String>,
    pub codec: Option<String>,
    pub source: Option<String>,
    pub version: i64,
    /// 用户手动选择的版本，自动规则不会替换
    pub locked: bool,
    pub select_reason: Option<String>,
    /// 关键字搜索得到、番名未完全确认的资源不会自动下载
    pub trusted: bool,
    /// 资源来自哪个站点（`Site::id`）；自定义 RSS 为空
    pub site: Option<String>,
    pub alternate_episode: Option<i64>,
    pub alternate_ep_to: Option<i64>,
    pub episode_pending: bool,
    /// 这个版本的下载进展：`downloaded` 已下完、`downloading` 下载中（含排队、暂停）、`failed` 下载失败；
    /// 还没有下载任务为空。只有资源列表查询会填
    #[sqlx(default)]
    pub download_state: Option<String>,
    #[sqlx(skip)]
    pub probe_state: Option<&'static str>,
    #[sqlx(skip)]
    pub probe_rate: Option<i64>,
}

pub(super) const RELEASE_COLUMNS: &str = "id, title, group_name, episode, resolution, subtitle, size, published_at, status, is_batch, ep_to, sub_format, codec, source, version, locked, select_reason, trusted, site, alternate_episode, alternate_ep_to, episode_pending";

/// 单个站点搜索的时限：全部来源时，个别站点卡住不拖累整次刷新
const SITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// `ANINEST_ONLINE_SOURCE_TIMEOUT_SECS`（1..=60，默认 3）：在线选源首屏最多等多久。
/// 慢速网络或 NAS 调大它时，每个来源的时限也随之放宽（见 `online_request_timeout`）
pub(crate) fn online_source_wait() -> std::time::Duration {
    let secs = std::env::var("ANINEST_ONLINE_SOURCE_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|s| s.clamp(1, 60))
        .unwrap_or(3);
    std::time::Duration::from_secs(secs)
}

/// 在线查询里每个来源的时限（同一站点的番剧页定位与系列名补搜共用）：至少 15 秒，
/// 不短于用户配置的等待时长。结果是逐个来源补进来的，这里只防止个别站点一直挂着
fn online_request_timeout() -> std::time::Duration {
    online_source_wait().max(std::time::Duration::from_secs(15))
}

async fn fetch_until<T>(deadline: Instant, request: impl Future<Output = AppResult<T>>) -> AppResult<T> {
    timeout_at(deadline, request).await.map_err(|_| AppError::Network("请求超时".into()))?
}

/// 匹配结果：(资源, 站点, 可信, 按条目精确确认)
struct Matched<'a> {
    accepted: Vec<(&'a FeedItem, Option<&'a str>, bool, bool)>,
    numbering: Numbering,
    sequel: bool,
    series_groups: HashSet<String>,
    exact: usize,
    likely: usize,
}

/// 一个来源返回的资源
#[derive(Clone)]
struct Batch {
    /// 资源站 ID；None 表示自定义 RSS
    site: Option<String>,
    items: Vec<FeedItem>,
    /// 按番剧条目精确定位（番剧页 RSS）：全部可信
    verified: bool,
}

/// 已确认番剧的资源标题里的番名写法（繁体、罗马音等），用来识别其他站点上同一部番
fn title_aliases(title: &str) -> Vec<String> {
    let p = parse_title(title);
    let Some(t) = p.title else { return Vec::new() };
    let suffix = p.season.filter(|s| *s > 1).map(|s| format!(" Season {s}")).unwrap_or_default();
    t.split(['/', '|', '／'])
        .map(str::trim)
        .filter(|part| {
            let n = super::matching::normalize(part);
            // 过短的英文片段（如 TV、BD）容易误配，不作为番名
            n.chars().count() >= 2 && !(n.is_ascii() && n.len() < 4)
        })
        .map(|part| format!("{part}{suffix}"))
        .collect()
}

/// 已确认资源（番剧页 RSS、条目 ID 一致）里的番名写法，作为其他站点关键字结果的补充番名
fn confirmed_aliases(batches: &[Batch], anime_id: i64, offset: i64, own_names: &[&str]) -> Vec<String> {
    // 续作：章节推算出偏移，或订阅自己的番名带季数（偏移可能因章节请求失败、章节重新编号而为 0）
    let sequel = offset > 0 || own_names.iter().any(|n| has_season_marker(n));
    let mut aliases: Vec<String> = Vec::new();
    for b in batches {
        for item in b.items.iter().filter(|i| b.verified || i.bgm_id == Some(anime_id)) {
            for a in title_aliases(&item.title) {
                // 续作的已确认资源也常不写季数，这样的写法会把前几季的资源当成本番，只取带季数的
                if sequel && !has_season_marker(&a) {
                    continue;
                }
                if aliases.len() < 30 && !aliases.contains(&a) {
                    aliases.push(a);
                }
            }
        }
    }
    aliases
}

/// 补充数据给订阅刷新的提示；没有数据时全部为空，行为与没有补充数据时一致
#[derive(Default)]
struct Hints {
    /// 番剧页型站点上的番剧 ID
    page_id: Option<String>,
    /// 按站点路径格式区分的搜索词
    terms: Vec<(crate::providers::bangumi_data::SearchDialect, String)>,
    /// 繁体中文名：译名与简体中文名不同时，另按它搜一次
    hant: Option<String>,
    aliases: Vec<String>,
    /// 数据表明是第二季以后
    sequel: bool,
    /// 续作所属系列第一季的番名：番名只写篇章名（「吞噬星空 宇宙篇」）时，靠它按系列名搜索
    root_series: Option<String>,
}

impl Hints {
    fn new(entry: Option<&crate::providers::bangumi_data::Entry>) -> Self {
        let Some(e) = entry else { return Self::default() };
        Self {
            page_id: e.page_id.clone(),
            terms: e.search_terms.clone(),
            hant: e.hant.clone(),
            aliases: e.aliases.clone(),
            sequel: e.season.is_some(),
            root_series: None,
        }
    }

    /// 某个搜索型站点要搜的关键字：订阅关键字（及原名），加上适用于该站的搜索词；
    /// 续作有搜索词时用它代替系列名（搜索词本来就按系列整理，不写季数），请求数不增加
    fn keywords<'a>(&'a self, site: &Site, keyword: &'a str, original: &'a str, series: Option<&'a str>) -> Vec<&'a str> {
        let mut list = site.keywords(keyword, original);
        let term = site.dialect().and_then(|d| self.terms.iter().find(|(t, _)| *t == d)).map(|(_, t)| t.as_str());
        match (term, series) {
            (Some(t), _) => list.push(t),
            (None, Some(s)) => list.push(s),
            (None, None) => {}
        }
        // 繁体译名与简体中文名只是字形不同时（转简体后相同）不必再搜
        if let Some(h) = self.hant.as_deref()
            && super::matching::normalize(h) != super::matching::normalize(keyword)
            && term.is_none()
        {
            list.push(h);
        }
        let mut seen = Vec::new();
        list.retain(|k| {
            let n = super::matching::normalize(k);
            !k.trim().is_empty() && !seen.contains(&n) && {
                seen.push(n);
                true
            }
        });
        list
    }
}

/// 续作再按系列名搜一次：不写季数、按绝对集数发布的资源搜「某某 第二季」搜不到，取回后按集数判断季度。
/// 系列名先取订阅关键字去掉季数；关键字里没有季数（只写篇章名，如「吞噬星空 宇宙篇」）时取系列第一季的番名
fn series_keyword(keyword: &str, root_series: Option<&str>) -> Option<String> {
    let keyword = keyword.trim();
    let differs = |s: &str| !s.is_empty() && super::matching::normalize(s) != super::matching::normalize(keyword);
    let own = strip_season(keyword);
    if differs(&own) {
        return Some(own);
    }
    root_series.map(str::trim).filter(|s| differs(s)).map(str::to_owned)
}

/// 条目自己的别名（Bangumi 信息框等）：续作只取带季数的写法，不带季数的多半是系列名，会把前几季的资源当成本番
fn subject_aliases<'a>(aliases: impl IntoIterator<Item = &'a str>, offset: i64, own_names: &[&str]) -> Vec<&'a str> {
    let sequel = offset > 0 || own_names.iter().any(|n| has_season_marker(n));
    aliases
        .into_iter()
        .map(str::trim)
        .filter(|a| !a.is_empty() && (!sequel || has_season_marker(a)))
        .collect()
}

/// 跨站去重：同一个种子（哈希相同），或不同站点上标题相同且至少一方不知道哈希
#[derive(Default)]
struct Seen {
    by_hash: std::collections::HashMap<String, String>,
    /// 规范化标题 → (guid, 站点, 哈希)
    by_title: std::collections::HashMap<String, (String, Option<String>, Option<String>)>,
}

impl Seen {
    fn find(&self, hash: Option<&str>, title: &str, site: Option<&str>) -> Option<&str> {
        if let Some(g) = hash.and_then(|h| self.by_hash.get(h)) {
            return Some(g);
        }
        let (guid, seen_site, seen_hash) = self.by_title.get(&super::matching::normalize(title))?;
        (seen_site.as_deref() != site && (seen_hash.is_none() || hash.is_none())).then_some(guid.as_str())
    }

    fn add(&mut self, guid: &str, hash: Option<&str>, title: &str, site: Option<&str>) {
        if let Some(h) = hash {
            self.by_hash.entry(h.to_owned()).or_insert_with(|| guid.to_owned());
        }
        self.by_title
            .entry(super::matching::normalize(title))
            .or_insert_with(|| (guid.to_owned(), site.map(str::to_owned), hash.map(str::to_owned)));
    }
}

/// 在线点播查到的一条资源（未订阅也能查；不写资源表）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundRelease {
    pub guid: String,
    pub title: String,
    #[serde(skip)]
    pub torrent_url: String,
    /// RSS 声明的活跃做种与下载人数；缺失与明确的零分开处理。
    pub seeds: Option<u32>,
    pub leechers: Option<u32>,
    /// 规范化的小写十六进制 info hash（v1 40 位或 v2 64 位）；未知时为空，取得真实元数据后再归并
    pub info_hash: Option<String>,
    pub size: Option<i64>,
    pub published_at: Option<String>,
    /// 来源站点（`Site::id`），自定义 RSS 为空；同一种子在多个站点出现时合并在 `also_on`
    pub site: Option<String>,
    pub also_on: Vec<String>,
    pub trusted: bool,
    pub group: Option<String>,
    pub episode: Option<i64>,
    pub ep_to: Option<i64>,
    pub resolution: Option<&'static str>,
    pub subtitle: Option<&'static str>,
    pub is_batch: bool,
    pub sub_format: Option<&'static str>,
    pub codec: Option<&'static str>,
    pub source: Option<&'static str>,
    pub version: i64,
    pub alternate_episode: Option<i64>,
    pub alternate_ep_to: Option<i64>,
    /// 季内集号与绝对集号无法区分，需用户核对
    pub episode_pending: bool,
}

/// 一个来源这次查询的结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceReport {
    /// 站点 ID；自定义 RSS 为空
    pub site: Option<String>,
    pub name: String,
    pub ok: bool,
    /// 还在查询（在线查询逐个来源返回，未返回的来源既不算成功也不算失败）
    pub pending: bool,
    /// 返回的条目数（匹配前）
    pub items: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineSearch {
    pub releases: Vec<FoundRelease>,
    pub sources: Vec<SourceReport>,
    /// 还有来源（或 Bangumi 章节）没返回，结果之后会补全
    pub pending: bool,
}

/// 在线查询的固定上下文：每返回一个来源都用它重新匹配
struct OnlineContext {
    sub: Subscription,
    name: String,
    name_cn: String,
    air_date: Option<String>,
    eps: Option<i64>,
    known_aliases: String,
    hints: Hints,
    film_series: Option<Vec<String>>,
}

/// 一个来源的查询状态：外层 `None` 表示还没返回，内层 `None` 表示失败或超时
type Arrived<T> = Option<Option<T>>;

/// 在线查询目前收到的来源
struct OnlineFound {
    /// (站点 ID, 站点名, 结果)，按启用顺序
    sites: Vec<(String, String, Arrived<Batch>)>,
    /// 按番剧页定位的站点在 `sites` 里的位置
    page_site: Option<usize>,
    /// 自定义 RSS；没配置时为 `None`
    feed: Option<Arrived<Vec<FeedItem>>>,
    chapters: Arrived<Vec<Episode>>,
}

/// 在线查询里一个来源的返回
enum Arrival {
    Site(usize, Option<Batch>),
    Feed(Option<Vec<FeedItem>>),
    Chapters(Option<Vec<Episode>>),
}

/// 前端可修改的订阅字段；未提供的字段保持不变。
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionPatch {
    pub status: Option<String>,
    pub keyword: Option<String>,
    pub custom_feed_url: Option<String>,
    pub group_name: Option<String>,
    pub resolution: Option<String>,
    pub subtitle: Option<String>,
    pub include_words: Option<String>,
    pub exclude_words: Option<String>,
    /// 手动集数偏移；负数表示恢复自动
    pub episode_offset: Option<i64>,
    /// 从第几集开始追；0 或负数表示全部
    pub start_episode: Option<i64>,
    /// 跳过的集，如「3, 7-9」；空串表示不跳过
    pub skipped_episodes: Option<String>,
    pub include_any: Option<bool>,
    /// 归档（同时暂停）或取消归档（恢复追番）
    pub archived: Option<bool>,
    /// 接受的降级档位，逗号分隔；空串表示撤销
    pub accepted_downgrade: Option<String>,
    /// 确认下载范围（含「全部」）：在线模式新增的长番确认后才自动下载。改起始集或跳过的集同样视为确认
    pub confirm_range: Option<bool>,
}

impl SubscriptionPatch {
    /// 是否修改了影响选源的偏好（修改后需要重新评估尚未开始下载的集）
    pub fn affects_selection(&self) -> bool {
        self.group_name.is_some()
            || self.resolution.is_some()
            || self.subtitle.is_some()
            || self.include_words.is_some()
            || self.exclude_words.is_some()
            || self.episode_offset.is_some()
            || self.confirm_range.is_some()
            || self.start_episode.is_some()
            || self.skipped_episodes.is_some()
            || self.include_any.is_some()
            || self.accepted_downgrade.is_some()
    }
}

/// 追番后可接受的降级：按当前要求缺 `missing` 这些集，接受 `tiers` 后能补上 `fillable`
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DowngradeOffer {
    /// 已播出、要追、还没有版本的集数
    pub needed: usize,
    pub missing: Vec<i64>,
    pub fillable: Vec<i64>,
    pub tiers: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshOutcome {
    pub new_releases: usize,
    pub selected: usize,
    /// 洗版后被替换版本的下载任务，由调用方从内核移除
    #[serde(skip)]
    pub replaced_tasks: Vec<i64>,
}

/// 资源记录 → 选择规则的候选
/// 自动选集视同已有的集：已选的版本、媒体库里已有的集（`have`）、用户不追的集
pub(super) fn chosen_ranges(sub: &Subscription, rows: &[ReleaseView], have: &[(i64,)]) -> Vec<Chosen> {
    let ep = |e: Option<i64>| e.and_then(|e| u32::try_from(e).ok());
    let mut chosen: Vec<Chosen> = rows
        .iter()
        .filter(|r| r.status == "selected")
        .filter_map(|r| {
            let from = ep(r.episode)?;
            Some(Chosen {
                from,
                to: ep(r.ep_to).unwrap_or(from).max(from),
                group: r.group_name.clone(),
                locked: r.locked,
            })
        })
        .collect();
    // 媒体库里已有的集（导入、扫描或旧任务留下的文件）视同已选：不再单独下载，也不洗版。
    // 不锁定：已完结的番仍可用合集补缺集，合集里已有的集整理时保留原文件
    for e in have.iter().filter_map(|(e,)| ep(Some(*e))) {
        chosen.push(Chosen {
            from: e,
            to: e,
            group: None,
            locked: false,
        });
    }
    // 用户不追的集（起始集之前、跳过的）视同已锁定：不单独下载，也不选包含它们的合集
    for (from, to) in sub.skipped_ranges() {
        if let (Some(from), Some(to)) = (ep(Some(from)), ep(Some(to))) {
            chosen.push(Chosen {
                from,
                to,
                group: None,
                locked: true,
            });
        }
    }
    chosen
}

pub(super) fn candidate(r: &ReleaseView) -> Candidate {
    let ep = |e: Option<i64>| e.and_then(|e| u32::try_from(e).ok());
    Candidate {
        id: r.id,
        title: r.title.clone(),
        group: r.group_name.clone(),
        episode: ep(r.episode),
        ep_to: ep(r.ep_to),
        resolution: r.resolution.clone(),
        subtitle: r.subtitle.clone(),
        is_batch: r.is_batch,
        sub_format: r.sub_format.clone(),
        source: r.source.clone(),
        version: u32::try_from(r.version).unwrap_or(1),
        size: r.size,
        published_at: r.published_at.clone(),
    }
}

/// 为什么换源：决定是否受「每集只换一次」限制，以及选择理由的前缀
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchMode {
    /// 下载停滞：每集只换一次
    Stalled,
    /// 坏种（拿不到有效的种子文件）：必须换，不受次数限制
    BadTorrent,
    /// 并行下载中某个来源几乎没有进度：轮换到还没试过的版本，不受次数限制
    DeadSource,
}

/// 下载停滞时的处理
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Switch {
    /// 换成这个版本
    To { release: i64, reason: String },
    /// 放弃当前版本，按正常规则重新选（没有进度的合集）
    Reselect,
    /// 正在后台比较同集候选，保留原任务和监测窗口。
    Testing,
    /// 没有可换的版本，继续下载
    Keep,
}

/// 洗版的时限：发布一周内的集
const UPGRADE_DAYS: i64 = 7;

/// 解析后写入 release 表的字段
struct ReleaseFields {
    /// 编号确定不属于本番（见 [`Numbering::outside`]）：不入库，已入库的清除
    outside: bool,
    group: Option<String>,
    episode: Option<i64>,
    ep_to: Option<i64>,
    resolution: Option<&'static str>,
    subtitle: Option<&'static str>,
    is_batch: bool,
    sub_format: Option<&'static str>,
    codec: Option<&'static str>,
    source: Option<&'static str>,
    version: i64,
    alternate_episode: Option<i64>,
    alternate_ep_to: Option<i64>,
    episode_pending: bool,
    proven_absolute: bool,
}

/// RSS 原始时间与逐集放送日对照，只接受条目级已核实的当周单集首发。
fn absolute_by_airdate(episodes: &[Episode], relative: i64, absolute: i64, published: chrono::DateTime<Utc>) -> bool {
    let airdate = |ep| {
        episodes
            .iter()
            .find(|e| e.ep == Some(ep as f64))
            .and_then(|e| NaiveDate::parse_from_str(e.airdate.as_deref()?, "%Y-%m-%d").ok())
    };
    let (Some(early), Some(late)) = (airdate(absolute), airdate(relative)) else {
        return false;
    };
    let day = (published + Duration::hours(9)).date_naive();
    (early..=early + Duration::days(3)).contains(&day) && day <= late - Duration::days(3)
}

/// 本季编号的证据：发布时间不能单独证明（用系列编号的字幕组也可能在本季该集播出当周补发系列第 N 集），
/// 还要同一字幕组在本季发过只能按本季编号理解的集号（不大于偏移，减去偏移就小于 1），且没发过只能按系列编号理解的集号。
/// `group_numbers` 是该组在本订阅里单集资源的原始编号。
fn relative_by_group_and_airdate(
    episodes: &[Episode],
    numbering: Numbering,
    group_numbers: &[i64],
    relative: i64,
    absolute: i64,
    published: chrono::DateTime<Utc>,
) -> bool {
    let Some(offset) = numbering.offset.filter(|o| *o > 0) else {
        return false;
    };
    let total = numbering.total.filter(|t| *t > 0);
    let local_only = group_numbers.iter().any(|n| (1..=offset).contains(n));
    let series_only = total.is_some_and(|t| group_numbers.iter().any(|n| *n > t));
    if !local_only || series_only {
        return false;
    }
    let airdate = |ep| {
        episodes
            .iter()
            .find(|e| e.ep == Some(ep as f64))
            .and_then(|e| NaiveDate::parse_from_str(e.airdate.as_deref()?, "%Y-%m-%d").ok())
    };
    let (Some(early), Some(late)) = (airdate(absolute), airdate(relative)) else {
        return false;
    };
    let day = (published + Duration::hours(9)).date_naive();
    // 两种解释的播出日相隔足够远，发布日落在本季该集播出后一周内
    late - early >= Duration::days(28) && (late - Duration::days(1)..=late + Duration::days(7)).contains(&day)
}

/// 按系列绝对集号发布的字幕组：它的某条资源（单集或合集）按本季编号理解时，那几集在发布时还远没播出，
/// 只能是系列编号（第二季播到第 20 集时发布的「[49-50]」）。同组的其他资源也按系列编号理解。
fn series_numbered_groups<'a>(items: impl IntoIterator<Item = &'a FeedItem>, numbering: Numbering, episodes: &[Episode]) -> HashSet<String> {
    let airdate = |ep: i64| {
        episodes
            .iter()
            .find(|e| e.ep == Some(ep as f64))
            .and_then(|e| NaiveDate::parse_from_str(e.airdate.as_deref()?, "%Y-%m-%d").ok())
    };
    let mut groups = HashSet::new();
    for item in items {
        let Some(published) = item.published_at else { continue };
        let p = parse_title(&item.title);
        let Some(group) = p.group.clone() else { continue };
        let [Some(relative), Some(absolute)] = numbering.interpretations(&p) else {
            continue;
        };
        let (Some(late), Some(early)) = (airdate(relative.last), airdate(absolute.last)) else {
            continue;
        };
        let day = (published + Duration::hours(9)).date_naive();
        // 按系列编号理解的那几集已播出，按本季编号理解的还要再等 28 天及以上（超前点播、放送表误差都到不了这么远）
        if day >= early - Duration::days(1) && day <= late - Duration::days(28) {
            groups.insert(group);
        }
    }
    groups
}

/// 按系列编号发布的字幕组的资源，整段都在本季之前：是前几季的（跨两季的合集不算）
fn earlier_season_of_series_group(title: &str, numbering: Numbering, groups: &HashSet<String>) -> bool {
    let p = parse_title(title);
    if p.group.as_ref().is_none_or(|g| !groups.contains(g)) || p.season.is_some() || p.title.as_deref().is_some_and(has_season_marker) {
        return false;
    }
    let Some(offset) = numbering.offset.filter(|o| *o > 0) else { return false };
    p.numbered_range().is_some_and(|r| r.last <= offset)
}

fn release_fields(title: &str, numbering: Numbering, sequel: bool, airing: Option<(&[Episode], chrono::DateTime<Utc>)>) -> ReleaseFields {
    let mut p = parse_title(title);
    // 只有一集的番（剧场版、单集 OVA）：资源通常不写集号，没有明确写成合集的就是第 1 集。
    // `[Fin]` `BDRip` 这类整季标记对剧场版没有意义；`[265]` 是编码（H.265）不是集号
    let single = numbering.total == Some(1);
    if single && p.batch_range.is_none() && p.episode.is_some_and(|e| e == 264 || e == 265) {
        p.episode = None;
    }
    let whole_film = single && p.numbered_range().is_none() && !(p.is_batch && pack_marked(title));
    if whole_film {
        p.is_batch = false;
    }
    let [relative, absolute] = if whole_film {
        [Some(super::numbering::EpisodeRange { first: 1, last: 1 }), None]
    } else {
        numbering.interpretations(&p)
    };
    let proven_absolute = relative.zip(absolute).zip(airing).is_some_and(|((r, a), (episodes, published))| {
        !p.is_batch && p.version == 1 && p.source != Some("bdrip") && absolute_by_airdate(episodes, r.first, a.first, published)
    });
    let range = if proven_absolute { absolute } else { relative.or(absolute) };
    let alternate = if relative.is_some() && !proven_absolute { absolute } else { None };
    let unknown_sequel = sequel && numbering.offset.is_none() && p.season.is_none();
    let episode_pending = p.numbered_range().is_some() && (range.is_none() || alternate.is_some() || unknown_sequel);
    ReleaseFields {
        outside: numbering.outside(&p),
        group: p.group,
        // 偏移未知的续作：按标题编号给出候选，待用户确认
        episode: range.map(|r| r.first),
        ep_to: range.filter(|_| p.is_batch).map(|r| r.last),
        alternate_episode: alternate.map(|r| r.first),
        alternate_ep_to: alternate.filter(|_| p.is_batch).map(|r| r.last),
        episode_pending,
        proven_absolute,
        resolution: p.resolution.map(|r| r.as_str()),
        subtitle: p.subtitle.map(|s| s.as_str()),
        is_batch: p.is_batch,
        sub_format: p.sub_format.map(|f| f.as_str()),
        codec: p.codec,
        source: p.source,
        version: i64::from(p.version),
    }
}

/// 版本 `old` 被 `new` 替换：`old` 已完成的任务在 `new` 整理入库后移除；
/// 原先等着 `old` 入库再清理的更早版本，改为等 `new`（连续换版时不丢清理）
async fn mark_replaced(tx: &mut sqlx::SqliteConnection, old: i64, new: i64) -> AppResult<()> {
    sqlx::query("UPDATE download_task SET replaced_by = ? WHERE (release_id = ? AND completed_at IS NOT NULL) OR replaced_by = ?")
        .bind(new)
        .bind(old)
        .bind(old)
        .execute(&mut *tx)
        .await?;
    Ok(())
}

/// 资源标题与番名比较；`S02E03` 里的季号不在番名中，补成季数标记一并核对
/// 资源标题中用于比对的番名：`S2E05` 这类写法的季数并入番名
fn release_name(title: &str) -> String {
    let p = parse_title(title);
    let mut t = p.title.unwrap_or_default();
    if let Some(season) = p.season.filter(|s| *s > 1) {
        t = format!("{t} Season {season}");
    }
    t
}

fn release_title_match(title: &str, names: &[&str]) -> TitleMatch {
    title_matches(&release_name(title), names)
}

/// 剧场版订阅：只凭去掉「剧场版」字样的别名（常就是同名 TV 的番名）对上的资源可能是 TV 整季包，入库但不自动下载
fn only_by_stripped_alias(m: TitleMatch, title: &str, strict: &[&str], has_stripped: bool) -> TitleMatch {
    match m {
        TitleMatch::Exact if has_stripped && release_title_match(title, strict) != TitleMatch::Exact => TitleMatch::Likely,
        m => m,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeasonFit {
    This,
    /// 集数与前几季重合、只凭发布时间推断属于本季（也可能是前几季的 BD 等后发资源）
    Probable,
    Other,
    Unknown,
}

/// 本季在系列中的位置：Bangumi 章节推算的偏移（本季第一集的绝对序号 - 1）、本季集数与开播日期
#[derive(Debug, Clone, Copy)]
struct SeasonSpan {
    offset: i64,
    eps: Option<i64>,
    air_date: Option<NaiveDate>,
}

impl SeasonSpan {
    /// 没写季数的资源按集数判断属于哪一季。续作常按系列绝对集数发布（第二季第 1 集写作 29），
    /// 第一季的订阅不能把它当成第 29 集，第二季的订阅也不能因为标题没写「第二季」就丢掉它。
    fn fit(&self, title: &str, published: Option<chrono::DateTime<Utc>>) -> SeasonFit {
        let p = parse_title(title);
        let Some(raw) = p.numbered_range() else { return SeasonFit::Unknown };
        let [relative, absolute] = (Numbering {
            offset: Some(self.offset),
            total: self.eps,
            season: None,
        })
        .interpretations(&p);
        if absolute.is_some() {
            return SeasonFit::This;
        }
        if relative.is_none() {
            return SeasonFit::Other;
        }
        if self.offset > 0 && raw.first <= self.offset {
            let after_air = match (published, self.air_date) {
                (Some(p), Some(d)) => p.date_naive() >= d - Duration::days(14),
                _ => false,
            };
            return if after_air { SeasonFit::Probable } else { SeasonFit::Other };
        }
        SeasonFit::Unknown
    }
}

/// 关键字搜索结果的番名判断，再按集数修正季度：标题没写季数时，集数不在本季范围内的不是本番
fn keyword_match(item: &FeedItem, names: &[&str], span: &SeasonSpan) -> TitleMatch {
    let name = release_name(&item.title);
    let m = title_matches(&name, names);
    if has_season_marker(&name) {
        return m;
    }
    match span.fit(&item.title, item.published_at) {
        SeasonFit::Other => TitleMatch::No,
        // 原名「某某2」这类带数字的写法包含系列名会先得出 Likely，系列名一致、集数落在本季的同样可信
        SeasonFit::This if m != TitleMatch::Exact && same_series(&name, names) => TitleMatch::Exact,
        // 只凭发布时间判断的入库供手动选择，不自动下载
        SeasonFit::Probable if m == TitleMatch::Exact || same_series(&name, names) => TitleMatch::Likely,
        // 续作订阅里不写季数、也无法按集数确认的资源（如不带集数的全集）可能是前几季的：不自动下载
        SeasonFit::Unknown if span.offset > 0 && m == TitleMatch::Exact => TitleMatch::Likely,
        _ => m,
    }
}

/// 已完结判断：已知完结时刻（补充数据）已过；否则按开播日期 + 总集数周 + 一周缓冲推算
fn is_completed(air_date: Option<&str>, eps: Option<i64>, ended_at: Option<i64>, now: chrono::DateTime<Utc>) -> bool {
    if ended_at.is_some_and(|e| e <= now.timestamp()) {
        return true;
    }
    let today = now.date_naive();
    let (Some(date), Some(eps)) = (air_date.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()), eps.filter(|e| *e > 0)) else {
        return false;
    };
    today > date + Duration::weeks(eps + 1)
}

#[derive(FromRow)]
struct AnimeRow {
    id: i64,
    name: String,
    name_cn: String,
    cover: Option<String>,
    air_date: Option<String>,
    air_weekday: Option<i64>,
    eps: Option<i64>,
    score: Option<f64>,
    platform: Option<String>,
}

impl From<AnimeRow> for AnimeSummary {
    fn from(r: AnimeRow) -> Self {
        AnimeSummary {
            id: r.id,
            name: r.name,
            name_cn: r.name_cn,
            cover: r.cover,
            air_date: r.air_date,
            air_weekday: r.air_weekday.and_then(|w| u8::try_from(w).ok()),
            score: r.score,
            rank: None,
            eps: r.eps,
            platform: r.platform,
            popularity: 0,
            airing: None,
        }
    }
}

pub struct SubscriptionService<'a> {
    pub db: &'a SqlitePool,
    state: Option<&'a crate::core::state::AppState>,
}

impl<'svc> SubscriptionService<'svc> {
    pub fn new(db: &'svc SqlitePool) -> Self {
        Self { db, state: None }
    }

    pub fn live(state: &'svc crate::core::state::AppState) -> Self {
        Self {
            db: &state.db,
            state: Some(state),
        }
    }

    fn speeds(&self, sub: &Subscription, settings: &Settings, kind: super::speed::Kind, eligible: &[&Candidate]) -> Option<rules::Speeds> {
        let Some(state) = self.state.filter(|_| cfg!(aninest_lt) && settings.subscription.speed_selection) else {
            return Some(rules::Speeds::new());
        };
        if !state.gate.open() || sub.status != "active" || sub.draft {
            return None;
        }
        state.library_probes.request(sub.id, state.gate.epoch(), kind, eligible)
    }

    /// 下载范围未确认的长番（或总集数未知的在线新增番）、同步来还没确认下载的追番不自动下载
    pub async fn range_allows_auto(&self, id: i64) -> AppResult<bool> {
        let row: Option<(bool, Option<i64>, bool)> =
            sqlx::query_as("SELECT s.range_confirmed, a.eps, s.download_hold FROM subscription s LEFT JOIN anime a ON a.id = s.anime_id WHERE s.id = ?")
                .bind(id)
                .fetch_optional(self.db)
                .await?;
        Ok(row.is_none_or(|(confirmed, eps, hold)| !hold && crate::core::policy::range_allows_auto(confirmed, eps)))
    }

    pub async fn upsert_anime(&self, a: &AnimeSummary) -> AppResult<()> {
        sqlx::query(
            "INSERT INTO anime (id, name, name_cn, cover, air_date, air_weekday, eps, score, platform) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, name_cn = excluded.name_cn, cover = excluded.cover, air_date = excluded.air_date,
             air_weekday = excluded.air_weekday, eps = excluded.eps, score = excluded.score, platform = excluded.platform, updated_at = CURRENT_TIMESTAMP",
        )
        .bind(a.id)
        .bind(&a.name)
        .bind(&a.name_cn)
        .bind(&a.cover)
        .bind(&a.air_date)
        .bind(a.air_weekday.map(i64::from))
        .bind(a.eps)
        .bind(a.score)
        .bind(&a.platform)
        .execute(self.db)
        .await?;
        Ok(())
    }

    /// 记下补充数据里的完结时刻与每周放送时刻：用于判断能否下合集、安排检查节奏。
    /// 没有数据时保留原值（数据暂时取不到不等于不再有效）
    async fn save_schedule(&self, anime_id: i64, entry: Option<&crate::providers::bangumi_data::Entry>) -> AppResult<()> {
        let Some(e) = entry else { return Ok(()) };
        sqlx::query("UPDATE anime SET ended_at = ?, weekly_at = ? WHERE id = ? AND (ended_at IS NOT ? OR weekly_at IS NOT ?)")
            .bind(e.end)
            .bind(e.weekly)
            .bind(anime_id)
            .bind(e.end)
            .bind(e.weekly)
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 记下条目别名（打开详情页、追番时取得，不额外请求）
    pub async fn save_aliases(&self, anime_id: i64, aliases: &[String]) -> AppResult<()> {
        sqlx::query("UPDATE anime SET aliases = ? WHERE id = ? AND aliases <> ?")
            .bind(aliases.join("\n"))
            .bind(anime_id)
            .bind(aliases.join("\n"))
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 追番。已追则直接返回现有订阅（幂等）；有未确认的草稿时直接转正。
    /// `range` 是追番时选的下载范围，与建订阅写在同一条语句里（定时刷新不会先按「全部」选集）；已追番时忽略。
    /// `range_confirmed`：下载范围是否已确认。在线模式一键追番不选范围时为 false，确认前不自动下载长番
    pub async fn subscribe_with(&self, bangumi: &Bangumi, anime_id: i64, range: Option<EpisodeRange>, range_confirmed: bool) -> AppResult<SubscriptionView> {
        // 资源库模式（range_confirmed 为真）沿用长番必须选范围；在线模式一键追番，范围留待确认
        let require_range = range_confirmed;
        let range_confirmed = range_confirmed || range.is_some();
        if let Some(existing) = self.find_by_anime(anime_id).await? {
            return Ok(existing);
        }
        let draft: Option<(Option<i64>,)> =
            sqlx::query_as("SELECT a.eps FROM subscription s JOIN anime a ON a.id = s.anime_id WHERE s.anime_id = ? AND s.draft = 1")
                .bind(anime_id)
                .fetch_optional(self.db)
                .await?;
        if let Some((episodes,)) = draft {
            let (start, skipped) = EpisodeRange::for_follow(range, episodes, require_range)?;
            sqlx::query(
                "UPDATE subscription SET draft = 0, created_at = CURRENT_TIMESTAMP, start_episode = ?, skipped_episodes = ?, range_confirmed = ? WHERE anime_id = ? AND draft = 1",
            )
            .bind(start)
            .bind(&skipped)
            .bind(range_confirmed)
            .bind(anime_id)
            .execute(self.db)
            .await?;
            if let Some(existing) = self.find_by_anime(anime_id).await? {
                return Ok(existing);
            }
        }
        let detail = bangumi.detail(anime_id).await?;
        let (start, skipped) = EpisodeRange::for_follow(range, detail.base.eps, require_range)?;
        self.upsert_anime(&detail.base).await?;
        self.save_aliases(anime_id, &detail.aliases).await?;
        sqlx::query(
            "INSERT INTO subscription (anime_id, keyword, start_episode, skipped_episodes, range_confirmed) VALUES (?, ?, ?, ?, ?) ON CONFLICT(anime_id) DO NOTHING",
        )
            .bind(anime_id)
            .bind(detail.base.display_name())
            .bind(start)
            .bind(&skipped)
            .bind(range_confirmed)
            .execute(self.db)
            .await?;
        self.find_by_anime(anime_id).await?.ok_or(AppError::NotFound)
    }

    /// 追番前的草稿订阅（指定字幕组模式）：已正式追番时返回 `(id, false)`；否则复用或新建草稿，返回 `(id, true)`
    pub async fn subscribe_draft(&self, bangumi: &Bangumi, anime_id: i64) -> AppResult<(i64, bool)> {
        let row: Option<(i64, bool)> = sqlx::query_as("SELECT id, draft FROM subscription WHERE anime_id = ?")
            .bind(anime_id)
            .fetch_optional(self.db)
            .await?;
        if let Some((id, draft)) = row {
            return Ok((id, draft));
        }
        let detail = bangumi.detail(anime_id).await?;
        self.upsert_anime(&detail.base).await?;
        self.save_aliases(anime_id, &detail.aliases).await?;
        self.insert_draft(anime_id, detail.base.display_name()).await
    }

    async fn insert_draft(&self, anime_id: i64, keyword: &str) -> AppResult<(i64, bool)> {
        sqlx::query("INSERT INTO subscription (anime_id, keyword, draft) VALUES (?, ?, 1) ON CONFLICT(anime_id) DO NOTHING")
            .bind(anime_id)
            .bind(keyword)
            .execute(self.db)
            .await?;
        let (id, draft): (i64, bool) = sqlx::query_as("SELECT id, draft FROM subscription WHERE anime_id = ?")
            .bind(anime_id)
            .fetch_one(self.db)
            .await?;
        Ok((id, draft))
    }

    /// 草稿转正并写入用户选定的字幕组与版本（字幕组为空表示按自动选种追番）。之后由调用方重新选种。
    pub async fn confirm_draft(
        &self,
        id: i64,
        group: Option<&str>,
        version: Option<&rules::VersionPin>,
        range: Option<EpisodeRange>,
        range_confirmed: bool,
    ) -> AppResult<()> {
        // 同 `subscribe_with`：资源库模式长番必须选范围；在线模式不选范围的记为待确认
        let require_range = range_confirmed;
        let range_confirmed = range_confirmed || range.is_some();
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let draft: Option<(bool, Option<i64>)> = sqlx::query_as("SELECT s.draft, a.eps FROM subscription s JOIN anime a ON a.id = s.anime_id WHERE s.id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        let Some((draft, episodes)) = draft else { return Err(AppError::NotFound) };
        if draft {
            let (start, skipped) = EpisodeRange::for_follow(range, episodes, require_range)?;
            let group = group.map(str::trim).filter(|g| !g.is_empty());
            Self::check_group(group)?;
            sqlx::query(
                "UPDATE subscription SET draft = 0, created_at = CURRENT_TIMESTAMP, group_name = ?, pinned_version = ?,
                 resolution = NULL, subtitle = NULL, start_episode = ?, skipped_episodes = ?, range_confirmed = ? WHERE id = ?",
            )
            .bind(group)
            .bind(group.and(version).map(rules::VersionPin::key))
            .bind(start)
            .bind(skipped)
            .bind(range_confirmed)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// 写入指定的字幕组与版本；字幕组为空时同时清除版本（回到自动选种）。
    /// 版本精确限定了清晰度与字幕，单部番的清晰度、字幕偏好一并清空。
    /// 导入订阅时恢复指定的字幕组与版本
    pub async fn pin_version(&self, id: i64, group: Option<&str>, version: Option<&rules::VersionPin>) -> AppResult<()> {
        self.set_pin(id, group, version).await
    }

    async fn set_pin(&self, id: i64, group: Option<&str>, version: Option<&rules::VersionPin>) -> AppResult<()> {
        let group = group.map(str::trim).filter(|g| !g.is_empty());
        Self::check_group(group)?;
        let version = group.and(version).map(rules::VersionPin::key);
        sqlx::query("UPDATE subscription SET group_name = ?, pinned_version = ?, resolution = NULL, subtitle = NULL WHERE id = ?")
            .bind(group)
            .bind(version)
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 未完成的下载任务（中途换字幕组前由调用方先从内核移除）
    /// 返回（任务、是否已交给下载内核、对应资源）
    pub async fn unfinished_tasks(&self, id: i64) -> AppResult<Vec<(i64, bool, Option<i64>)>> {
        Ok(sqlx::query_as(
            "SELECT id, attempts > 0 AND info_hash IS NOT NULL, release_id FROM download_task WHERE subscription_id = ? AND completed_at IS NULL",
        )
        .bind(id)
        .fetch_all(self.db)
        .await?)
    }

    /// 字幕组名称校验（中途换组时在移除任务之前做）
    pub fn check_group(group: Option<&str>) -> AppResult<()> {
        if group.map(str::trim).is_some_and(|g| g.chars().count() > 100) {
            return Err(AppError::validation("groupName", "字幕组名称过长"));
        }
        Ok(())
    }

    /// 中途更换字幕组：已下载完成的集保留（锁定，不被洗版换掉）；其余集退回候选后按新字幕组重新选择。
    /// 调用方应先移除这部番未完成的下载任务（[`Self::unfinished_tasks`]），`released` 为这些任务对应的资源：
    /// 移除任务会把资源标为忽略，这里恢复为候选，以后换回原字幕组时仍能选到。返回新选出的数量。
    pub async fn switch_group(
        &self,
        id: i64,
        group: Option<&str>,
        version: Option<&rules::VersionPin>,
        released: &[i64],
        settings: &Settings,
    ) -> AppResult<usize> {
        let sub = self.get(id).await?;
        if sub.draft {
            return Err(AppError::NotFound);
        }
        self.set_pin(id, group, version).await?;
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        for rid in released {
            sqlx::query(
                "UPDATE release SET status = 'available', select_reason = NULL, locked = 0 WHERE id = ? AND subscription_id = ? AND status = 'ignored'",
            )
            .bind(rid)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        let done = "SELECT t.release_id FROM download_task t WHERE t.release_id IS NOT NULL AND t.completed_at IS NOT NULL";
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE release SET locked = 1 WHERE subscription_id = ? AND status = 'selected' AND id IN ({done})"
        )))
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE release SET status = 'available', select_reason = NULL, locked = 0
             WHERE subscription_id = ? AND status = 'selected' AND id NOT IN ({done})"
        )))
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.auto_select(&self.get(id).await?, settings).await
    }

    /// 放弃草稿（只删草稿，不动正式订阅）
    pub async fn discard_draft(&self, id: i64) -> AppResult<()> {
        sqlx::query("DELETE FROM subscription WHERE id = ? AND draft = 1")
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 清理放置过久的草稿（弹窗被直接关掉、应用中途退出）
    pub async fn cleanup_drafts(&self) -> AppResult<u64> {
        let done = sqlx::query("DELETE FROM subscription WHERE draft = 1 AND created_at < datetime('now', '-1 hour')")
            .execute(self.db)
            .await?;
        Ok(done.rows_affected())
    }

    pub async fn unsubscribe(&self, id: i64) -> AppResult<()> {
        // 只删除订阅记录与候选资源；下载任务与媒体文件由调用方先行清理
        sqlx::query("DELETE FROM subscription WHERE id = ?").bind(id).execute(self.db).await?;
        Ok(())
    }

    #[cfg(test)]
    pub async fn update(&self, id: i64, patch: SubscriptionPatch) -> AppResult<SubscriptionView> {
        Ok(self.update_with_delta(id, patch).await?.0)
    }

    /// 手动集数偏移改变 `delta` 后，媒体库中已整理文件的集数整体平移并按新集数改名
    pub async fn relabel_library(&self, id: i64, delta: i64, library_dir: &std::path::Path) -> AppResult<bool> {
        let lib = crate::library::service::Library { db: self.db };
        if delta == 0 || lib.shift_episodes(id, delta).await? == 0 {
            return Ok(false);
        }
        lib.migrate_layout(library_dir).await?;
        Ok(true)
    }

    /// 修改订阅，同时返回手动集数偏移的变化量（读取与写入在同一个写事务里，并发保存不会互相覆盖）。
    pub async fn update_with_delta(&self, id: i64, patch: SubscriptionPatch) -> AppResult<(SubscriptionView, i64)> {
        let range_flag = patch
            .confirm_range
            .or((patch.start_episode.is_some() || patch.skipped_episodes.is_some()).then_some(true));
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let mut sub = sqlx::query_as::<_, Subscription>("SELECT * FROM subscription WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AppError::NotFound)?;
        let offset_before = sub.effective_offset();
        let patch_offset_changed = patch.episode_offset.is_some();
        let opt = |v: String| Some(v.trim().to_owned()).filter(|v| !v.is_empty());
        if let Some(s) = patch.status {
            if !matches!(s.as_str(), "active" | "paused") {
                return Err(AppError::validation_t("status", "statusInvalid", &[], "状态无效"));
            }
            sub.status = s;
        }
        if let Some(k) = patch.keyword {
            let k = k.trim().to_owned();
            if k.is_empty() || k.chars().count() > 100 {
                return Err(AppError::validation_t("keyword", "keywordLength", &[], "搜索关键字需为 1 到 100 个字符"));
            }
            if k != sub.keyword {
                sub.feed_url = None; // 关键字变化后重新定位
            }
            sub.keyword = k;
        }
        if let Some(u) = patch.custom_feed_url {
            let u = opt(u);
            if let Some(url) = &u {
                validate_feed_url(url)?;
            }
            sub.custom_feed_url = u;
        }
        if patch.group_name.is_some() || patch.resolution.is_some() || patch.subtitle.is_some() {
            // 手动改了字幕组、清晰度或字幕：原先指定的版本不再适用
            sub.pinned_version = None;
        }
        if patch.resolution.is_some() || patch.subtitle.is_some() {
            // 改了清晰度或字幕要求：之前接受的降级作废
            sub.accepted_downgrade = String::new();
        }
        if let Some(g) = patch.group_name {
            sub.group_name = opt(g);
        }
        if let Some(r) = patch.resolution {
            let r = opt(r);
            if r.as_deref().is_some_and(|r| !matches!(r, "2160p" | "1080p" | "720p" | "any")) {
                return Err(AppError::validation_t("resolution", "resolutionInvalid", &[], "清晰度无效"));
            }
            sub.resolution = r;
        }
        if let Some(s) = patch.subtitle {
            let s = opt(s);
            if s.as_deref().is_some_and(|s| !matches!(s, "zh-Hans" | "zh-Hant" | "any")) {
                return Err(AppError::validation_t("subtitle", "subtitleInvalid", &[], "字幕语言无效"));
            }
            sub.subtitle = s;
        }
        if let Some(w) = patch.include_words {
            rules::parse_words(&w).map_err(|e| AppError::validation("includeWords", format!("正则无效 {e}")))?;
            sub.include_words = w.trim().to_owned();
        }
        if let Some(w) = patch.exclude_words {
            rules::parse_words(&w).map_err(|e| AppError::validation("excludeWords", format!("正则无效 {e}")))?;
            sub.exclude_words = w.trim().to_owned();
        }
        if let Some(any) = patch.include_any {
            sub.include_any = any;
        }
        if let Some(list) = patch.accepted_downgrade {
            sub.accepted_downgrade = join_tiers(&parse_tiers(&list)?);
        }
        if let Some(n) = patch.start_episode {
            if n > MAX_EPISODE {
                return Err(AppError::validation("startEpisode", format!("起始集需在 1 到 {MAX_EPISODE} 之间")));
            }
            sub.start_episode = (n > 1).then_some(n);
        }
        if let Some(list) = patch.skipped_episodes {
            let set = episode_set(&list).map_err(|e| AppError::validation("skippedEpisodes", e))?;
            sub.skipped_episodes = format_episode_set(&set);
        }
        if sub.status == "active" {
            // 恢复追番即取消归档
            sub.archived_at = None;
        }
        match patch.archived {
            Some(true) if sub.archived_at.is_none() => {
                sub.status = "paused".into();
                sub.archived_at = Some(Utc::now().format("%Y-%m-%d %H:%M:%S").to_string());
            }
            Some(false) if sub.archived_at.is_some() => {
                sub.status = "active".into();
                sub.archived_at = None;
            }
            _ => {}
        }
        if let Some(o) = patch.episode_offset {
            if o > 2000 {
                return Err(AppError::validation_t(
                    "episodeOffset",
                    "range",
                    &[("min", "0".into()), ("max", "2000".into())],
                    "集数偏移需在 0 到 2000 之间",
                ));
            }
            sub.episode_offset = (o >= 0).then_some(o);
        }
        sqlx::query(
            "UPDATE subscription SET status = ?, keyword = ?, feed_url = ?, custom_feed_url = ?, group_name = ?, resolution = ?, subtitle = ?, include_words = ?, exclude_words = ?, episode_offset = ?,
             start_episode = ?, skipped_episodes = ?, include_any = ?, archived_at = ?, pinned_version = ?, accepted_downgrade = ? WHERE id = ?",
        )
        .bind(&sub.status)
        .bind(&sub.keyword)
        .bind(&sub.feed_url)
        .bind(&sub.custom_feed_url)
        .bind(&sub.group_name)
        .bind(&sub.resolution)
        .bind(&sub.subtitle)
        .bind(&sub.include_words)
        .bind(&sub.exclude_words)
        .bind(sub.episode_offset)
        .bind(sub.start_episode)
        .bind(&sub.skipped_episodes)
        .bind(sub.include_any)
        .bind(&sub.archived_at)
        .bind(&sub.pinned_version)
        .bind(&sub.accepted_downgrade)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if let Some(confirmed) = range_flag {
            sub.range_confirmed = confirmed;
            // 重新选了下载范围：之前略过的已看集按新范围重新算
            sub.local_skipped = String::new();
            sqlx::query("UPDATE subscription SET range_confirmed = ?, local_skipped = '' WHERE id = ?")
                .bind(confirmed)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        if patch_offset_changed {
            Self::invalidate_numbering(&mut tx, id).await?;
        }
        tx.commit().await?;
        if patch_offset_changed {
            self.reparse(&sub).await?;
        }
        // 只在新旧偏移都已知时平移已入库文件
        let delta = offset_before.zip(sub.effective_offset()).map_or(0, |(before, after)| after - before);
        Ok((self.view(sub).await?, delta))
    }

    pub(crate) async fn invalidate_numbering(tx: &mut sqlx::SqliteConnection, id: i64) -> AppResult<()> {
        sqlx::query("UPDATE release SET parser_version = 0, episode_pending = 1 WHERE subscription_id = ? AND episode_confirmed = 0")
            .bind(id)
            .execute(tx)
            .await?;
        Ok(())
    }

    pub async fn get(&self, id: i64) -> AppResult<Subscription> {
        sqlx::query_as::<_, Subscription>("SELECT * FROM subscription WHERE id = ?")
            .bind(id)
            .fetch_optional(self.db)
            .await?
            .ok_or(AppError::NotFound)
    }

    pub async fn find_by_anime(&self, anime_id: i64) -> AppResult<Option<SubscriptionView>> {
        match sqlx::query_as::<_, Subscription>("SELECT * FROM subscription WHERE anime_id = ? AND draft = 0")
            .bind(anime_id)
            .fetch_optional(self.db)
            .await?
        {
            Some(s) => Ok(Some(self.view(s).await?)),
            None => Ok(None),
        }
    }

    /// 数据库里记下的番剧资料（追番、入库时保存）：Bangumi 连不上、又没有缓存时，详情页靠它显示并播放本地文件。
    /// 没有简介、标签与章节
    pub async fn local_detail(&self, anime_id: i64) -> AppResult<Option<AnimeDetail>> {
        let row: Option<AnimeRow> = sqlx::query_as("SELECT id, name, name_cn, cover, air_date, air_weekday, eps, score, platform FROM anime WHERE id = ?")
            .bind(anime_id)
            .fetch_optional(self.db)
            .await?;
        Ok(row.map(|row| AnimeDetail {
            base: row.into(),
            summary: String::new(),
            tags: Vec::new(),
            aliases: Vec::new(),
            episodes: Vec::new(),
        }))
    }

    pub async fn list(&self) -> AppResult<Vec<SubscriptionView>> {
        let subs = sqlx::query_as::<_, Subscription>("SELECT * FROM subscription WHERE draft = 0 ORDER BY status ASC, created_at DESC")
            .fetch_all(self.db)
            .await?;
        let mut out = Vec::with_capacity(subs.len());
        for s in subs {
            out.push(self.view(s).await?);
        }
        Ok(out)
    }

    async fn view(&self, subscription: Subscription) -> AppResult<SubscriptionView> {
        let anime: AnimeRow = sqlx::query_as("SELECT id, name, name_cn, cover, air_date, air_weekday, eps, score, platform FROM anime WHERE id = ?")
            .bind(subscription.anime_id)
            .fetch_one(self.db)
            .await?;
        let (release_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM release WHERE subscription_id = ?")
            .bind(subscription.id)
            .fetch_one(self.db)
            .await?;
        let ranges: Vec<(i64, Option<i64>)> = sqlx::query_as(
            "SELECT episode, ep_to FROM release WHERE subscription_id = ? AND status = 'selected' AND episode IS NOT NULL AND episode_pending = 0",
        )
        .bind(subscription.id)
        .fetch_all(self.db)
        .await?;
        let selected: std::collections::BTreeSet<i64> = ranges.into_iter().flat_map(|(a, b)| a..=b.unwrap_or(a).min(a + 500)).collect();
        let downloaded: Vec<(i64,)> =
            sqlx::query_as("SELECT DISTINCT episode FROM media_file WHERE anime_id = ? AND missing = 0 AND episode IS NOT NULL ORDER BY episode")
                .bind(subscription.anime_id)
                .fetch_all(self.db)
                .await?;
        // 已看按剧集级共同状态（本地与在线播放合并）；只计正式库里有的集，「已下 - 已看」才是本地未看数，
        // 在线已看第 2 集不会抵消正式库里未看的第 1 集
        let watched = crate::library::progress::watched_main_episodes(self.db, subscription.anime_id).await?;
        let watched_count = downloaded.iter().filter(|(e,)| watched.contains(e)).count() as i64;
        let (last_watched_at,): (Option<String>,) =
            sqlx::query_as("SELECT MAX(updated_at) FROM episode_progress WHERE anime_id = ? AND (finished=1 OR position>0)")
                .bind(subscription.anime_id)
                .fetch_one(self.db)
                .await?;
        Ok(SubscriptionView {
            subscription,
            anime: anime.into(),
            release_count,
            selected_episodes: selected.into_iter().collect(),
            downloaded_episodes: downloaded.into_iter().map(|(e,)| e).collect(),
            watched_count,
            last_watched_at,
            aired_episodes: None,
            missing_episodes: Vec::new(),
        })
    }

    pub async fn releases(&self, subscription_id: i64) -> AppResult<Vec<ReleaseView>> {
        let mut rows = sqlx::query_as::<_, ReleaseView>(sqlx::AssertSqlSafe(format!(
            "SELECT {RELEASE_COLUMNS},
               (SELECT CASE WHEN t.completed_at IS NOT NULL THEN 'downloaded' WHEN t.state = 'error' THEN 'failed' ELSE 'downloading' END
                FROM download_task t WHERE t.release_id = release.id AND t.superseded = 0
                ORDER BY t.completed_at IS NULL, t.id DESC LIMIT 1) AS download_state
             FROM release WHERE subscription_id = ? ORDER BY episode_pending DESC, episode DESC, published_at DESC LIMIT 300"
        )))
        .bind(subscription_id)
        .fetch_all(self.db)
        .await?;
        if let Some(state) = self.state
            && state.gate.open()
            && state.settings.read().await.subscription.speed_selection
        {
            state.library_probes.annotate(subscription_id, state.gate.epoch(), &mut rows);
        }
        Ok(rows)
    }

    /// 刷新单个订阅：拉取 RSS → 入库新资源 → 为缺失的集数自动选择最佳资源。
    /// 失败原因写入 `last_error`，需要用户留意的提示（例如来源未确认）写入 `last_notice`。
    pub async fn refresh(
        &self,
        custom: &CustomRss,
        sites: &SiteSearch,
        bangumi: &Bangumi,
        settings: &Settings,
        id: i64,
        policy: (&crate::core::policy::Gate, u64),
    ) -> AppResult<RefreshOutcome> {
        let mut sub = self.get(id).await?;
        let result = self.refresh_inner(custom, sites, bangumi, settings, &mut sub, policy).await;
        let (error, notice) = match &result {
            Ok((_, notice)) => (None, notice.clone()),
            Err(e) => (Some(e.to_string()), None),
        };
        // 刷新期间用户改了关键字或自定义 RSS 时，不把按旧设置定位到的地址写回
        sqlx::query(
            "UPDATE subscription SET last_checked_at = CURRENT_TIMESTAMP, last_error = ?, last_notice = ?,
             feed_url = CASE WHEN keyword = ? AND custom_feed_url IS ? THEN ? ELSE feed_url END WHERE id = ?",
        )
        .bind(&error)
        .bind(&notice)
        .bind(&sub.keyword)
        .bind(&sub.custom_feed_url)
        .bind(&sub.feed_url)
        .bind(id)
        .execute(self.db)
        .await?;
        result.map(|(o, _)| o)
    }

    /// 刷新超时被取消时记下结果，界面才能看到上次检查时间与原因
    pub async fn mark_timeout(&self, id: i64) {
        if let Err(e) = sqlx::query("UPDATE subscription SET last_checked_at = CURRENT_TIMESTAMP, last_error = ? WHERE id = ?")
            .bind("刷新超时，请检查网络或代理设置")
            .bind(id)
            .execute(self.db)
            .await
        {
            tracing::warn!(id, error = %e, "记录刷新超时失败");
        }
    }

    /// Bangumi 现已登记的正篇集数多于本地记录时更新总集数（只增不减），返回更新后的值
    async fn raise_eps(&self, anime_id: i64, eps: Option<i64>, registered: usize) -> AppResult<Option<i64>> {
        let Some(count) = i64::try_from(registered).ok().filter(|n| *n > eps.unwrap_or(0)) else {
            return Ok(eps);
        };
        sqlx::query("UPDATE anime SET eps = ? WHERE id = ? AND COALESCE(eps, 0) < ?")
            .bind(count)
            .bind(anime_id)
            .bind(count)
            .execute(self.db)
            .await?;
        Ok(Some(count))
    }

    async fn anime_info(&self, anime_id: i64) -> AppResult<(String, String, Option<String>, Option<i64>, String, Option<i64>)> {
        Ok(sqlx::query_as("SELECT name, name_cn, air_date, eps, aliases, ended_at FROM anime WHERE id = ?")
            .bind(anime_id)
            .fetch_one(self.db)
            .await?)
    }

    /// 番剧页型资源站：按番剧页定位的 RSS（可信）或退化为关键字搜索
    async fn page_items(&self, page: &PageSite, sub: &mut Subscription, names: &[&str], hint: Option<&str>) -> AppResult<(Vec<FeedItem>, bool)> {
        // 换了番剧页型资源站后，旧站点的 RSS 地址作废，重新定位
        if sub.feed_url.as_deref().is_some_and(|u| !page.owns(u)) {
            sub.feed_url = None;
        }
        let located_now = sub.feed_url.is_none();
        let locator = match &sub.feed_url {
            Some(url) => FeedLocator::Feed(url.clone()),
            None => page.locate(sub.anime_id, names, hint).await?,
        };
        let (locator, items) = match page.fetch(&locator).await {
            // 已保存的番剧 RSS 失效（站点改版、番剧页合并）：重新定位一次
            Err(AppError::NotFound) if !located_now => {
                let located = page.locate(sub.anime_id, names, hint).await?;
                let items = page.fetch(&located).await?;
                (located, items)
            }
            other => (locator, other?),
        };
        sub.feed_url = match &locator {
            FeedLocator::Feed(url) => Some(url.clone()),
            FeedLocator::Keyword(_) => None,
        };
        Ok((items, matches!(locator, FeedLocator::Feed(_))))
    }

    /// 从选中的资源站拉取资源：多个站点并发搜索，单个站点失败只记下站点名一并返回；全部失败才报错。
    /// 第一个番剧页型站点按番剧页定位，其余站点按关键字搜索。
    async fn fetch_sources(
        &self,
        search: &SiteSearch,
        list: &[&Site],
        sub: &mut Subscription,
        (original, name_cn): (&str, &str),
        hints: &Hints,
        deadline: Option<Instant>,
    ) -> AppResult<(Vec<Batch>, Vec<String>)> {
        let page_site = list.iter().position(|s| s.kind == SiteKind::BangumiPage);
        self.fetch_list(search, list, page_site, sub, (original, name_cn), hints, deadline).await
    }

    /// `fetch_sources` 的实现：`page_site` 指定按番剧页定位的站点（在线查询逐站调用时由调用方指定，
    /// 保持「只有第一个番剧页型站点按番剧页定位」的规则）
    #[allow(clippy::too_many_arguments)]
    async fn fetch_list(
        &self,
        search: &SiteSearch,
        list: &[&Site],
        page_site: Option<usize>,
        sub: &mut Subscription,
        (original, name_cn): (&str, &str),
        hints: &Hints,
        deadline: Option<Instant>,
    ) -> AppResult<(Vec<Batch>, Vec<String>)> {
        let mut failed = Vec::new();
        let keyword = sub.keyword.clone();
        let series = series_keyword(&keyword, hints.root_series.as_deref());
        let mut set = tokio::task::JoinSet::new();
        for (index, site) in list.iter().enumerate().filter(|(i, _)| Some(*i) != page_site) {
            for kw in hints.keywords(site, &keyword, original, series.as_deref()) {
                let (search, site, kw) = (search.clone(), (*site).clone(), kw.to_owned());
                set.spawn(async move {
                    let until = deadline.unwrap_or_else(|| Instant::now() + SITE_TIMEOUT);
                    let result = fetch_until(until, search.search(&site, &kw)).await;
                    (index, result)
                });
            }
        }

        let mut batches = Vec::new();
        let mut last_err = None;
        if let Some(i) = page_site {
            let site = list[i];
            let page = search.page_site(site);
            let names = [keyword.as_str(), name_cn, original];
            let request = self.page_items(&page, sub, &names, hints.page_id.as_deref());
            let result = match deadline {
                Some(until) => fetch_until(until, request).await,
                None => request.await,
            };
            match result {
                Ok((mut items, verified)) => {
                    // 没有番剧页、退化为关键字搜索的续作：再按系列名搜一次（「光阴之外 第二季」搜不到，「光阴之外」能搜到按系列集号发布的资源）
                    if let Some(s) = series.as_deref().filter(|_| !verified) {
                        let until = deadline.unwrap_or_else(|| Instant::now() + SITE_TIMEOUT);
                        match timeout_at(until, page.fetch(&FeedLocator::Keyword(s.to_owned()))).await {
                            Ok(Ok(more)) => {
                                for item in more {
                                    if !items.iter().any(|i| i.guid == item.guid) {
                                        items.push(item);
                                    }
                                }
                            }
                            Ok(Err(e)) => tracing::debug!(site = %site.id, error = %e, "番剧页型资源站按系列名搜索失败"),
                            Err(_) => tracing::debug!(site = %site.id, "番剧页型资源站按系列名搜索超时"),
                        }
                    }
                    batches.push(Batch {
                        site: Some(site.id.clone()),
                        items,
                        verified,
                    });
                }
                Err(e) => {
                    tracing::debug!(site = %site.id, error = %e, "番剧页型资源站获取失败");
                    failed.push(site.name.clone());
                    last_err = Some(e);
                }
            }
        }
        let mut results = Vec::new();
        while let Some(joined) = set.join_next().await {
            if let Ok(r) = joined {
                results.push(r);
            }
        }
        // 按资源站顺序合并，结果与完成先后无关
        results.sort_by_key(|(index, _)| *index);
        for (index, result) in results {
            let site = list[index];
            match result {
                Ok(items) => match batches.iter_mut().find(|b| b.site.as_deref() == Some(site.id.as_str())) {
                    Some(b) => b.items.extend(items),
                    None => batches.push(Batch {
                        site: Some(site.id.clone()),
                        items,
                        verified: false,
                    }),
                },
                Err(e) => {
                    tracing::debug!(site = %site.id, error = %e, "资源站搜索失败");
                    if !failed.contains(&site.name) {
                        failed.push(site.name.clone());
                    }
                    last_err = Some(e);
                }
            }
        }
        match last_err {
            Some(e) if batches.is_empty() => Err(e),
            _ => Ok((batches, failed)),
        }
    }

    async fn refresh_inner(
        &self,
        custom: &CustomRss,
        sites: &SiteSearch,
        bangumi: &Bangumi,
        settings: &Settings,
        sub: &mut Subscription,
        (gate, epoch): (&crate::core::policy::Gate, u64),
    ) -> AppResult<(RefreshOutcome, Option<String>)> {
        // 网络请求不持策略锁。写入前等待短暂的设置或下载操作，随后复核策略是否仍然有效。
        let library_effects = || gate.library_refresh(epoch, settings.general.watch_mode);
        let (name, name_cn, air_date, mut eps, known_aliases, _) = self.anime_info(sub.anime_id).await?;
        let extra = bangumi.data.entry(sub.anime_id, air_date.as_deref(), Utc::now().timestamp());
        self.save_schedule(sub.anime_id, extra.as_ref()).await?;
        // 续作与第一季共用系列目录：下载整理前先确定这部番属于哪个系列、第几季
        if let Err(e) = crate::library::series::resolve(self.db, bangumi, sub.anime_id).await {
            tracing::warn!(id = sub.anime_id, error = %e, "解析番剧所属系列失败，暂按独立番剧整理");
        }
        // 媒体库里已有系列目录时写上信息文件（系列第一季的信息），媒体服务器按 ID 刮削
        // 续作（系列第二季以后，不含剧场版等衍生作品）所属系列第一季的番名，按系列名搜索时用
        let mut root_series = None;
        // 剧场版所属 TV 系列的番名；还没解析出是剧场版时为 None
        let mut film_series: Option<Vec<String>> = None;
        if let Some(folder) = crate::library::series::folder(self.db, sub.anime_id).await? {
            let root = crate::library::series::root(self.db, sub.anime_id).await?;
            if folder.film.is_some() {
                film_series = Some(
                    root.iter()
                        .filter(|r| r.id != sub.anime_id)
                        .flat_map(|r| [r.name.clone(), r.name_cn.clone()])
                        .collect(),
                );
            }
            if !folder.is_specials() {
                root_series = root.as_ref().filter(|r| r.id != sub.anime_id).map(|r| r.series_name());
            }
            let show = folder.show_dir(&settings.storage.library_dir);
            let root_extra = match &root {
                Some(r) if r.id != sub.anime_id => bangumi.data.entry(r.id, r.air_date.as_deref(), Utc::now().timestamp()),
                _ => extra.clone(),
            };
            let series_name = root.as_ref().map(|r| r.series_name()).unwrap_or_else(|| folder.title.clone());
            let info = crate::library::sidecar::ShowInfo {
                bangumi_id: root.as_ref().map_or(sub.anime_id, |r| r.id),
                title: &series_name,
                original: root.as_ref().map_or(name.as_str(), |r| r.name.as_str()),
                air_date: root.as_ref().map_or(air_date.as_deref(), |r| r.air_date.as_deref()),
                tmdb: root_extra.as_ref().and_then(|e| e.tmdb_show),
            };
            if let Some(_effects) = library_effects().await
                && let Err(e) = crate::library::sidecar::write(&crate::library::fsutil::long_path(&show), &info)
            {
                tracing::warn!(id = sub.anime_id, error = %e, "写入番剧信息文件失败");
            }
        }
        let mut hints = Hints::new(extra.as_ref());
        hints.root_series = root_series;
        let selected = settings.subscription.selected_sites();
        let (batches, failed) = if let Some(url) = &sub.custom_feed_url {
            let batch = Batch {
                site: None,
                items: custom.fetch(url).await?,
                verified: false,
            };
            (vec![batch], Vec::new())
        } else {
            if selected.is_empty() {
                return Err(AppError::validation_t(
                    "subscription.sites",
                    if settings.subscription.sites.is_empty() {
                        "noSites"
                    } else {
                        "noEnabledSites"
                    },
                    &[],
                    if settings.subscription.sites.is_empty() {
                        "还没有添加资源站：请到设置里粘贴资源站链接添加"
                    } else {
                        "资源站都已停用：请到设置里启用至少一个资源站"
                    },
                ));
            }
            self.fetch_sources(sites, &selected, sub, (&name, &name_cn), &hints, None).await?
        };

        let registered = tokio::time::timeout(std::time::Duration::from_secs(20), bangumi.episodes(sub.anime_id))
            .await
            .ok()
            .and_then(Result::ok);
        // 追番后 Bangumi 才补登的集数（例如先登记 12 集、播出后改成 24 集）：总集数只增不减，
        // 否则后面的集会被当成续作的资源而不选
        if let Some(list) = registered.as_deref() {
            eps = self.raise_eps(sub.anime_id, eps, list.len()).await?;
        }
        // 手动把集数偏移设为 0 时不用章节推算偏移与集号
        let chapters = if sub.episode_offset == Some(0) { None } else { registered };
        if sub.episode_offset.is_none() {
            // 章节或前传链请求失败时沿用已有偏移，不把已知偏移改成未知
            let resolved = match chapters.as_deref().map(direct_offset) {
                None => None,
                Some(Some(0)) => match tokio::time::timeout(std::time::Duration::from_secs(15), bangumi.chain_offset(sub.anime_id)).await {
                    Ok(Ok(found)) => Some((found, true)),
                    _ => None,
                },
                Some(direct) => Some((direct, false)),
            };
            if let Some((offset, chained)) = resolved
                && let Some(_effects) = library_effects().await
            {
                let source = offset.map(|n| if chained && n > 0 { "chain" } else { "direct" });
                // 章节从 1 编号、前传链又推不出偏移的 TV 番可能是续作：集号一律待确认
                let unresolved = if chained && offset.is_none() {
                    sqlx::query_scalar::<_, bool>("SELECT COALESCE(platform = 'TV', 0) FROM anime WHERE id = ?")
                        .bind(sub.anime_id)
                        .fetch_one(self.db)
                        .await?
                } else {
                    offset.is_none() && sub.offset_unresolved
                };
                if sub.auto_offset != offset || sub.offset_source.as_deref() != source || sub.offset_unresolved != unresolved {
                    let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
                    sqlx::query(
                        "UPDATE subscription SET auto_offset = ?, offset_source = ?, offset_unresolved = ?,
                    legacy_auto_offset = MAX(legacy_auto_offset, COALESCE(auto_offset, 0)) WHERE id = ?",
                    )
                    .bind(offset)
                    .bind(source)
                    .bind(unresolved)
                    .bind(sub.id)
                    .execute(&mut *tx)
                    .await?;
                    Self::invalidate_numbering(&mut tx, sub.id).await?;
                    tx.commit().await?;
                    sub.legacy_auto_offset = sub.legacy_auto_offset.max(sub.auto_offset.unwrap_or(0));
                    sub.offset_unresolved = unresolved;
                    sub.auto_offset = offset;
                    sub.offset_source = source.map(str::to_owned);
                }
            }
        }
        let Matched {
            accepted,
            numbering,
            sequel,
            series_groups,
            exact,
            likely,
        } = self
            .match_batches(
                sub,
                &batches,
                chapters.as_deref(),
                eps,
                &name,
                &name_cn,
                &known_aliases,
                &hints,
                film_series.as_ref(),
                air_date.as_deref(),
            )
            .await?;

        let effects = library_effects().await;
        let mut seen = Seen::default();
        let existing: Vec<(String, Option<String>, String, Option<String>)> =
            sqlx::query_as("SELECT guid, info_hash, title, site FROM release WHERE subscription_id = ?")
                .bind(sub.id)
                .fetch_all(self.db)
                .await?;
        for (guid, hash, title, site) in &existing {
            seen.add(guid, hash.as_deref(), title, site.as_deref());
        }

        let mut tx = self.db.begin().await?;
        let mut new_releases = 0;
        for (item, site, trusted, verified) in accepted {
            // 其他站点已收录的同一资源：不重复入库，只按新证据提升可信度
            let duplicate = seen.find(item.info_hash.as_deref(), &item.title, site).map(str::to_owned);
            let airing = if verified { chapters.as_deref().zip(item.published_at) } else { None };
            let f = release_fields(&item.title, numbering, sequel, airing);
            if f.outside {
                continue;
            }
            let inserted = match &duplicate {
                Some(_) => 0,
                None => {
                    let res = sqlx::query(
                        "INSERT INTO release (subscription_id, guid, title, torrent_url, info_hash, size, published_at, group_name, episode, ep_to, resolution, subtitle,
                         is_batch, sub_format, codec, source, version, parser_version, trusted, site, alternate_episode, alternate_ep_to, episode_pending)
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(subscription_id, guid) DO NOTHING",
                    )
                    .bind(sub.id)
                    .bind(&item.guid)
                    .bind(&item.title)
                    .bind(&item.torrent_url)
                    .bind(&item.info_hash)
                    .bind(item.size.and_then(|s| i64::try_from(s).ok()))
                    // 没有发布日期时以首次入库时间代替，等待窗口才能到期
                    .bind(item.published_at.unwrap_or_else(Utc::now).to_rfc3339())
                    .bind(&f.group)
                    .bind(f.episode)
                    .bind(f.ep_to)
                    .bind(f.resolution)
                    .bind(f.subtitle)
                    .bind(f.is_batch)
                    .bind(f.sub_format)
                    .bind(f.codec)
                    .bind(f.source)
                    .bind(f.version)
                    .bind(PARSER_VERSION)
                    .bind(trusted)
                    .bind(site)
                    .bind(f.alternate_episode).bind(f.alternate_ep_to).bind(f.episode_pending)
                    .execute(&mut *tx)
                    .await?;
                    seen.add(&item.guid, item.info_hash.as_deref(), &item.title, site);
                    res.rows_affected()
                }
            };
            new_releases += inserted as usize;
            if inserted == 0 && trusted {
                // 先由搜索结果以不可信入库、后由确认过的来源再次返回：按新证据改为可信
                sqlx::query("UPDATE release SET trusted = 1 WHERE subscription_id = ? AND guid = ? AND trusted = 0")
                    .bind(sub.id)
                    .bind(duplicate.as_deref().unwrap_or(&item.guid))
                    .execute(&mut *tx)
                    .await?;
                if effects.is_some() && f.proven_absolute {
                    // 同标题的镜像补齐原始发布时间证据，人工确认优先。
                    sqlx::query(
                        "UPDATE release SET episode = ?, ep_to = NULL, alternate_episode = NULL, alternate_ep_to = NULL,
                        episode_pending = 0, parser_version = ? WHERE subscription_id = ? AND guid = ?
                        AND title = ? AND episode_pending = 1 AND episode_confirmed = 0",
                    )
                    .bind(f.episode)
                    .bind(PARSER_VERSION)
                    .bind(sub.id)
                    .bind(duplicate.as_deref().unwrap_or(&item.guid))
                    .bind(&item.title)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }
        tx.commit().await?;
        if effects.is_some() {
            self.reparse(sub).await?;
            self.adopt_series_numbering(sub.id, &series_groups).await?;
            if let Some(episodes) = chapters.as_deref() {
                self.resolve_local_numbers(sub.id, numbering, episodes).await?;
            }
        }
        // 没有按番剧页定位到的来源、也没有确认过番名的资源时提示用户
        let keyword_only = !batches.iter().any(|b| b.site.is_none() || b.verified);
        let mut notices = Vec::new();
        if keyword_only && exact == 0 {
            let single = (selected.len() == 1).then(|| selected[0]);
            let page_only = single.is_some_and(|s| s.kind == SiteKind::BangumiPage);
            let label = match single {
                Some(s) if page_only => format!("{}未找到对应番剧页，", s.name),
                _ => String::new(),
            };
            notices.push(if likely > 0 {
                format!("需确认来源：{label}按关键字找到的资源番名不完全一致，未自动下载。可在资源列表中手动选择版本")
            } else {
                format!("{}暂无这部番的资源", single.map_or("已添加的资源站", |s| s.name.as_str()))
            });
        }
        if !failed.is_empty() {
            notices.push(format!("部分来源暂时无法访问：{}", failed.join("、")));
        }
        let notice = (!notices.is_empty()).then(|| notices.join("；"));
        let mut outcome = RefreshOutcome {
            new_releases,
            ..Default::default()
        };
        // 按最新的订阅设置选源：刷新期间可能已被暂停或改了偏好
        let latest = self.get(sub.id).await?;
        let unchanged = latest.keyword == sub.keyword && latest.custom_feed_url == sub.custom_feed_url;
        if effects.is_some() && latest.status == "active" && !latest.draft && unchanged {
            let sub = &latest;
            outcome.selected = self.auto_select(sub, settings).await?;
            if settings.subscription.auto_upgrade {
                let (n, tasks) = self.upgrade(sub, settings).await?;
                outcome.selected += n;
                outcome.replaced_tasks = tasks;
            }
        }
        Ok((outcome, notice))
    }

    /// 在线点播：查一部番的全部可用资源（所有启用的资源站，加上这部番已配置的自定义 RSS）。
    /// 未追番也能用：用番剧信息临时构造查询上下文，不建订阅、不写资源表；匹配规则与订阅刷新共用
    pub async fn online_search(
        &self,
        custom: &CustomRss,
        sites: &SiteSearch,
        bangumi: &Bangumi,
        settings: &Settings,
        anime_id: i64,
        progress: &mut (dyn FnMut(&OnlineSearch) + Send),
    ) -> AppResult<OnlineSearch> {
        let known: Option<(i64,)> = sqlx::query_as("SELECT id FROM anime WHERE id = ?")
            .bind(anime_id)
            .fetch_optional(self.db)
            .await?;
        if known.is_none() {
            let detail = bangumi.detail(anime_id).await?;
            self.upsert_anime(&detail.base).await?;
            self.save_aliases(anime_id, &detail.aliases).await?;
        }
        let (name, name_cn, air_date, eps, known_aliases, _) = self.anime_info(anime_id).await?;
        let existing: Option<Subscription> = sqlx::query_as("SELECT * FROM subscription WHERE anime_id = ? AND draft = 0")
            .bind(anime_id)
            .fetch_optional(self.db)
            .await?;
        let sub = existing.unwrap_or_else(|| Subscription::transient(anime_id, if name_cn.trim().is_empty() { &name } else { &name_cn }));
        let extra = bangumi.data.entry(anime_id, air_date.as_deref(), Utc::now().timestamp());
        let mut hints = Hints::new(extra.as_ref());
        let mut film_series: Option<Vec<String>> = None;
        if let Some(folder) = crate::library::series::folder(self.db, anime_id).await? {
            let root = crate::library::series::root(self.db, anime_id).await?;
            if folder.film.is_some() {
                film_series = Some(
                    root.iter()
                        .filter(|r| r.id != anime_id)
                        .flat_map(|r| [r.name.clone(), r.name_cn.clone()])
                        .collect(),
                );
            }
            if !folder.is_specials() {
                hints.root_series = root.as_ref().filter(|r| r.id != anime_id).map(|r| r.series_name());
            }
        }

        // 在线聚合与订阅选择分开：全部启用的资源站都查，资源库指定的站点只影响展示顺序
        let enabled: Vec<&Site> = settings.subscription.sites.iter().filter(|s| s.enabled).collect();
        if enabled.is_empty() && sub.custom_feed_url.is_none() {
            return Err(AppError::validation_t(
                "subscription.sites",
                if settings.subscription.sites.is_empty() {
                    "noSites"
                } else {
                    "noEnabledSites"
                },
                &[],
                if settings.subscription.sites.is_empty() {
                    "还没有添加资源站：请到设置里粘贴资源站链接添加"
                } else {
                    "资源站都已停用：请到设置里启用至少一个资源站"
                },
            ));
        }
        let ctx = OnlineContext {
            sub,
            name,
            name_cn,
            air_date,
            eps,
            known_aliases,
            hints,
            film_series,
        };
        // 各来源各自限时，互不等待：每返回一个来源就重新匹配一次并交给 `progress`，
        // 调用方据此先展示已到的结果，慢的来源查完后再补进来
        let until = Instant::now() + online_request_timeout();
        let page_site = enabled.iter().position(|s| s.kind == SiteKind::BangumiPage);
        let mut tasks: FuturesUnordered<std::pin::Pin<Box<dyn Future<Output = Arrival> + Send + '_>>> = FuturesUnordered::new();
        for (index, site) in enabled.iter().enumerate() {
            let (ctx, site) = (&ctx, *site);
            tasks.push(Box::pin(async move {
                let mut sub = ctx.sub.clone();
                let page = (page_site == Some(index)).then_some(0);
                let result = self
                    .fetch_list(sites, &[site], page, &mut sub, (&ctx.name, &ctx.name_cn), &ctx.hints, Some(until))
                    .await;
                Arrival::Site(index, result.ok().and_then(|(batches, _)| batches.into_iter().next()))
            }));
        }
        let feed_url = ctx.sub.custom_feed_url.clone();
        if let Some(url) = feed_url.clone() {
            tasks.push(Box::pin(async move { Arrival::Feed(fetch_until(until, custom.fetch(&url)).await.ok()) }));
        }
        tasks.push(Box::pin(
            async move { Arrival::Chapters(fetch_until(until, bangumi.episodes(anime_id)).await.ok()) },
        ));

        let mut found = OnlineFound {
            sites: enabled.iter().map(|s| (s.id.clone(), s.name.clone(), None)).collect(),
            page_site,
            feed: feed_url.map(|_| None),
            chapters: None,
        };
        progress(&self.online_assemble(&ctx, &found).await?);
        while let Some(arrival) = tasks.next().await {
            match arrival {
                Arrival::Site(i, batch) => found.sites[i].2 = Some(batch),
                Arrival::Feed(items) => found.feed = Some(Some(items)),
                Arrival::Chapters(c) => found.chapters = Some(c),
            }
            if !tasks.is_empty() {
                progress(&self.online_assemble(&ctx, &found).await?);
            }
        }
        if found.sites.iter().all(|s| matches!(s.2, Some(None))) {
            tracing::debug!(anime_id, "在线查询：资源站全部失败");
        }
        self.online_assemble(&ctx, &found).await
    }

    /// 按目前已返回的来源整理在线查询结果。来源按固定顺序合并（番剧页型站点在前、其余按设置顺序、最后自定义 RSS），
    /// 与返回先后无关，同一批数据每次整理结果相同
    async fn online_assemble(&self, ctx: &OnlineContext, found: &OnlineFound) -> AppResult<OnlineSearch> {
        let mut sub = ctx.sub.clone();
        let mut reports = Vec::new();
        let mut batches = Vec::new();
        let order = found
            .page_site
            .into_iter()
            .chain((0..found.sites.len()).filter(|i| Some(*i) != found.page_site));
        for i in order {
            if let Some(Some(b)) = &found.sites[i].2 {
                batches.push(b.clone());
            }
        }
        for (id, name, state) in &found.sites {
            // 同站多个关键词只要有一个成功，就保留该站结果。
            let batch = state.as_ref().and_then(Option::as_ref);
            reports.push(SourceReport {
                site: Some(id.clone()),
                name: name.clone(),
                ok: batch.is_some(),
                pending: state.is_none(),
                items: batch.map_or(0, |b| b.items.len()),
            });
        }
        if let Some(state) = &found.feed {
            let items = state.as_ref().and_then(Option::as_ref);
            reports.push(SourceReport {
                site: None,
                name: "RSS".into(),
                ok: items.is_some(),
                pending: state.is_none(),
                items: items.map_or(0, Vec::len),
            });
            if let Some(items) = items {
                batches.push(Batch {
                    site: None,
                    items: items.clone(),
                    verified: false,
                });
            }
        }
        let chapters = found.chapters.clone().flatten();
        let eps = match chapters.as_deref().map(|c| i64::try_from(c.len()).unwrap_or(0)) {
            Some(n) if n > ctx.eps.unwrap_or(0) => Some(n),
            _ => ctx.eps,
        };
        // 在线追番不会写回自动偏移。和未追番一样，缺少已知偏移时只在本次查询中推算。
        if sub.effective_offset().is_none()
            && let Some(Some(offset)) = chapters.as_deref().map(direct_offset)
        {
            sub.auto_offset = Some(offset);
        }
        let chapters = if sub.episode_offset == Some(0) { None } else { chapters };
        let Matched {
            accepted, numbering, sequel, ..
        } = self
            .match_batches(
                &sub,
                &batches,
                chapters.as_deref(),
                eps,
                &ctx.name,
                &ctx.name_cn,
                &ctx.known_aliases,
                &ctx.hints,
                ctx.film_series.as_ref(),
                ctx.air_date.as_deref(),
            )
            .await?;

        // 同一种子（哈希相同）或站点给的同一条目归并，保留来源；同名但哈希不同的分开保留
        let mut releases: Vec<FoundRelease> = Vec::new();
        for (item, site, trusted, verified) in accepted {
            let airing = if verified { chapters.as_deref().zip(item.published_at) } else { None };
            let f = release_fields(&item.title, numbering, sequel, airing);
            if f.outside {
                continue;
            }
            let hash = item.info_hash.as_deref().map(str::to_ascii_lowercase);
            let dup = releases.iter_mut().find(|r| match (&r.info_hash, &hash) {
                (Some(a), Some(b)) => a == b,
                _ => r.guid == item.guid && r.site.as_deref() == site,
            });
            if let Some(r) = dup {
                r.trusted |= trusted;
                r.seeds = r.seeds.or(item.seeds);
                r.leechers = r.leechers.or(item.leechers);
                if let Some(site) = site
                    && r.site.as_deref() != Some(site)
                    && !r.also_on.iter().any(|s| s == site)
                {
                    r.also_on.push(site.to_owned());
                }
                continue;
            }
            releases.push(FoundRelease {
                guid: item.guid.clone(),
                title: item.title.clone(),
                torrent_url: item.torrent_url.clone(),
                info_hash: hash,
                seeds: item.seeds,
                leechers: item.leechers,
                size: item.size.and_then(|s| i64::try_from(s).ok()),
                published_at: item.published_at.map(|d| d.to_rfc3339()),
                site: site.map(str::to_owned),
                also_on: Vec::new(),
                trusted,
                group: f.group,
                episode: f.episode,
                ep_to: f.ep_to,
                resolution: f.resolution,
                subtitle: f.subtitle,
                is_batch: f.is_batch,
                sub_format: f.sub_format,
                codec: f.codec,
                source: f.source,
                version: f.version,
                alternate_episode: f.alternate_episode,
                alternate_ep_to: f.alternate_ep_to,
                episode_pending: f.episode_pending,
            });
        }
        let pending = reports.iter().any(|r| r.pending) || found.chapters.is_none();
        Ok(OnlineSearch {
            releases,
            sources: reports,
            pending,
        })
    }

    /// 逐条判断资源是否属于这部番、是否可信（订阅刷新与在线点播共用；不写数据库）
    #[allow(clippy::too_many_arguments)]
    async fn match_batches<'a>(
        &self,
        sub: &Subscription,
        batches: &'a [Batch],
        chapters: Option<&[Episode]>,
        eps: Option<i64>,
        name: &str,
        name_cn: &str,
        known_aliases: &str,
        hints: &Hints,
        film_series: Option<&Vec<String>>,
        air_date: Option<&str>,
    ) -> AppResult<Matched<'a>> {
        let offset = sub.effective_offset().unwrap_or(0);
        let anime_id = sub.anime_id;
        let confirmed_item = |b: &Batch, i: &FeedItem| b.verified || i.bgm_id == Some(anime_id);
        let own_names = [name_cn, name, sub.keyword.as_str()];
        let numbering = sub.numbering(eps, &own_names);
        let sequel = sub.needs_offset(&own_names);
        // 补充数据说是第二季以后的，别名同样按续作处理
        let alias_offset = if hints.sequel { offset.max(1) } else { offset };
        let aliases = confirmed_aliases(batches, anime_id, alias_offset, &own_names);
        let mut names = own_names.to_vec();
        names.extend(aliases.iter().map(String::as_str));
        names.extend(subject_aliases(
            known_aliases.lines().chain(hints.aliases.iter().map(String::as_str)),
            alias_offset,
            &own_names,
        ));
        // 剧场版：番名写不写「剧场版」都算同一部（单集 OVA 不加，免得选上同名剧场版）
        let film = eps == Some(1)
            && sqlx::query_scalar::<_, Option<String>>("SELECT platform FROM anime WHERE id = ?")
                .bind(sub.anime_id)
                .fetch_optional(self.db)
                .await?
                .flatten()
                .is_some_and(|p| matches!(p.as_str(), "剧场版" | "劇場版"));
        let movie_aliases: Vec<String> = if film {
            names.iter().filter_map(|n| movie_alias(n)).collect()
        } else {
            Vec::new()
        };
        // 「剧场版 X」去掉字样后的 X 是所属 TV 的番名时（或还没解析出系列，无从判断）：只凭它对上的资源可能是 TV 整季包，
        // 入库但不自动下载。X 是剧场版自己的片名（「刀剑神域 进击篇 …」）时照常
        let (stripped, added): (Vec<&String>, Vec<&String>) = movie_aliases.iter().partition(|a| {
            a.starts_with("剧场版 ")
                || film_series
                    .as_ref()
                    .is_some_and(|tv| !tv.iter().any(|n| !n.trim().is_empty() && normalize(n) == normalize(a)))
        });
        let (added, stripped) = (stripped, added);
        names.extend(added.iter().map(|s| s.as_str()));
        let strict = names.clone();
        names.extend(stripped.iter().map(|s| s.as_str()));

        let span = SeasonSpan {
            offset,
            eps,
            air_date: air_date.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
        };
        // 逐条判断是否可信：番剧页 RSS 与条目 ID 一致的直接可信；关键字搜索结果按番名与集数范围校验
        // 同系列的资源里找按系列绝对集号发布的字幕组：它们的资源不必逐条待确认，前几季的直接排除
        let series_groups = chapters.map_or_else(HashSet::new, |episodes| {
            let names = names.as_slice();
            let related = batches.iter().flat_map(|b| {
                b.items.iter().filter(move |i| {
                    confirmed_item(b, i) || {
                        let n = release_name(&i.title);
                        same_series(&n, names) || title_matches(&n, names) != TitleMatch::No
                    }
                })
            });
            series_numbered_groups(related, numbering, episodes)
        });
        let mut accepted: Vec<(&FeedItem, Option<&str>, bool, bool)> = Vec::new();
        let (mut exact, mut likely) = (0, 0);
        for b in batches {
            let matches: Vec<TitleMatch> = b
                .items
                .iter()
                .map(|i| match b.site {
                    Some(_) if !b.verified && earlier_season_of_series_group(&i.title, numbering, &series_groups) => TitleMatch::No,
                    Some(_) if !b.verified => keyword_match(i, &names, &span),
                    _ => release_title_match(&i.title, &names),
                })
                .zip(&b.items)
                .map(|(m, i)| only_by_stripped_alias(m, &i.title, &strict, !stripped.is_empty()))
                .collect();
            // 自定义 RSS 里同时有本番和其他番剧时只信任番名一致的条目；全都对不上则视为本番专用 feed（命名方式不同）
            let custom_mixed = b.site.is_none() && matches.contains(&TitleMatch::Exact) && matches.iter().any(|m| *m != TitleMatch::Exact);
            for (item, m) in b.items.iter().zip(&matches) {
                let trusted = match (b.site.as_deref(), item.bgm_id) {
                    (None, _) => !custom_mixed || *m == TitleMatch::Exact,
                    _ if confirmed_item(b, item) => {
                        exact += 1;
                        true
                    }
                    // 站点明确标注为其他番剧
                    (Some(_), Some(_)) => continue,
                    // 关键字搜索的结果混有续作、剧场版、同名番：番名不符的丢弃，不完全一致的只入库不自动下载
                    (Some(_), None) => match m {
                        TitleMatch::Exact => {
                            exact += 1;
                            true
                        }
                        TitleMatch::Likely => {
                            likely += 1;
                            false
                        }
                        TitleMatch::No => continue,
                    },
                };
                accepted.push((item, b.site.as_deref(), trusted, confirmed_item(b, item)));
            }
        }
        Ok(Matched {
            accepted,
            numbering,
            sequel,
            series_groups,
            exact,
            likely,
        })
    }

    /// 按系列编号发布的字幕组：待确认的资源（单集与合集）改用系列编号换算后的集号。人工确认的不动。
    async fn adopt_series_numbering(&self, sub_id: i64, groups: &HashSet<String>) -> AppResult<usize> {
        let mut adopted = 0;
        for group in groups {
            adopted += sqlx::query(
                "UPDATE release SET episode = alternate_episode, ep_to = alternate_ep_to, alternate_episode = NULL, alternate_ep_to = NULL, episode_pending = 0
                 WHERE subscription_id = ? AND group_name = ? AND episode_pending = 1 AND episode_confirmed = 0 AND alternate_episode IS NOT NULL",
            )
            .bind(sub_id)
            .bind(group)
            .execute(self.db)
            .await?
            .rows_affected() as usize;
        }
        Ok(adopted)
    }

    /// 待确认的单集里，同组证据与播出日都指向本季编号的，确认为本季编号。人工确认的不动。
    async fn resolve_local_numbers(&self, sub_id: i64, numbering: Numbering, episodes: &[Episode]) -> AppResult<usize> {
        if numbering.offset.is_none_or(|o| o <= 0) {
            return Ok(0);
        }
        /// id、字幕组、本季编号、系列编号换算后的集号、发布时间
        type Pending = (i64, Option<String>, i64, i64, Option<String>);
        let pending: Vec<Pending> = sqlx::query_as(
            "SELECT id, group_name, episode, alternate_episode, published_at FROM release
             WHERE subscription_id = ? AND episode_pending = 1 AND episode_confirmed = 0 AND is_batch = 0 AND trusted = 1
               AND version = 1 AND COALESCE(source, '') <> 'bdrip' AND episode IS NOT NULL AND alternate_episode IS NOT NULL",
        )
        .bind(sub_id)
        .fetch_all(self.db)
        .await?;
        if pending.is_empty() {
            return Ok(0);
        }
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT group_name, title FROM release WHERE subscription_id = ? AND trusted = 1 AND is_batch = 0 AND group_name IS NOT NULL")
                .bind(sub_id)
                .fetch_all(self.db)
                .await?;
        let mut by_group: std::collections::HashMap<String, Vec<i64>> = std::collections::HashMap::new();
        for (group, title) in rows {
            if let Some(n) = parse_title(&title).episode {
                by_group.entry(group.to_lowercase()).or_default().push(i64::from(n));
            }
        }
        let mut resolved = 0;
        for (id, group, relative, absolute, published) in pending {
            let (Some(group), Some(published)) = (group, published.and_then(|p| chrono::DateTime::parse_from_rfc3339(&p).ok())) else {
                continue;
            };
            let numbers = by_group.get(&group.to_lowercase()).map(Vec::as_slice).unwrap_or_default();
            if relative_by_group_and_airdate(episodes, numbering, numbers, relative, absolute, published.with_timezone(&Utc)) {
                resolved += sqlx::query(
                    "UPDATE release SET alternate_episode = NULL, alternate_ep_to = NULL, episode_pending = 0
                     WHERE id = ? AND episode_pending = 1 AND episode_confirmed = 0 AND episode = ?",
                )
                .bind(id)
                .bind(relative)
                .execute(self.db)
                .await?
                .rows_affected() as usize;
            }
        }
        Ok(resolved)
    }

    /// 解析规则或集数偏移变化后，重新解析已入库的资源
    pub(crate) async fn reparse(&self, sub: &Subscription) -> AppResult<()> {
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let Some(sub) = sqlx::query_as::<_, Subscription>("SELECT * FROM subscription WHERE id = ?")
            .bind(sub.id)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(());
        };
        let rows: Vec<(i64, String, Option<i64>, Option<i64>)> =
            sqlx::query_as("SELECT id, title, episode, ep_to FROM release WHERE subscription_id = ? AND parser_version < ? AND episode_confirmed = 0")
                .bind(sub.id)
                .bind(PARSER_VERSION)
                .fetch_all(&mut *tx)
                .await?;
        if rows.is_empty() {
            tx.commit().await?;
            return Ok(());
        }
        let (name, name_cn, eps): (String, String, Option<i64>) = sqlx::query_as("SELECT name, name_cn, eps FROM anime WHERE id = ?")
            .bind(sub.anime_id)
            .fetch_one(&mut *tx)
            .await?;
        let names = [name.as_str(), name_cn.as_str(), sub.keyword.as_str()];
        let numbering = sub.numbering(eps, &names);
        let sequel = sub.needs_offset(&names);
        for (id, title, before, before_end) in rows {
            let f = release_fields(&title, numbering, sequel, None);
            // 确定不属于本番的资源：没被选中、也没有下载任务的直接清除（以前按「集号待确认」入库的）
            if f.outside {
                let gone = sqlx::query(
                    "DELETE FROM release WHERE id = ? AND status <> 'selected' AND locked = 0
                     AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.release_id = ?)",
                )
                .bind(id)
                .bind(id)
                .execute(&mut *tx)
                .await?;
                if gone.rows_affected() > 0 {
                    continue;
                }
            }
            if !f.episode_pending && (f.episode, f.ep_to) != (before, before_end) {
                sqlx::query(
                    "UPDATE release SET status = 'available', select_reason = NULL
                    WHERE id = ? AND status = 'selected' AND locked = 0
                    AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.release_id = ? AND (t.attempts > 0 OR t.state <> 'queued'))",
                )
                .bind(id)
                .bind(id)
                .execute(&mut *tx)
                .await?;
                sqlx::query(
                    "DELETE FROM download_task WHERE release_id = ? AND state = 'queued' AND attempts = 0
                    AND EXISTS (SELECT 1 FROM release WHERE id = ? AND status = 'available')",
                )
                .bind(id)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            }
            sqlx::query(
                "UPDATE release SET group_name = ?, episode = ?, ep_to = ?, resolution = ?, subtitle = ?, is_batch = ?, sub_format = ?, codec = ?, source = ?,
                 version = ?, parser_version = ?, alternate_episode = ?, alternate_ep_to = ?, episode_pending = ? WHERE id = ?",
            )
            .bind(&f.group)
            .bind(f.episode)
            .bind(f.ep_to)
            .bind(f.resolution)
            .bind(f.subtitle)
            .bind(f.is_batch)
            .bind(f.sub_format)
            .bind(f.codec)
            .bind(f.source)
            .bind(f.version)
            .bind(PARSER_VERSION)
            .bind(f.alternate_episode)
            .bind(f.alternate_ep_to)
            .bind(f.episode_pending)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn prefs(&self, sub: &Subscription, settings: &Settings) -> AppResult<Prefs> {
        let resolution = match sub.resolution.as_deref() {
            Some("2160p") => Resolution::P2160,
            Some("1080p") => Resolution::P1080,
            Some("720p") => Resolution::P720,
            Some("any") => Resolution::Any,
            _ => settings.subscription.preferred_resolution,
        };
        let subtitle = match sub.subtitle.as_deref() {
            Some("zh-Hans") => SubtitleLanguage::ZhHans,
            Some("zh-Hant") => SubtitleLanguage::ZhHant,
            Some("any") => SubtitleLanguage::Any,
            _ => settings.subscription.subtitle_language,
        };
        let (_, _, air_date, eps, _, ended_at) = self.anime_info(sub.anime_id).await?;
        let s = &settings.subscription;
        // 指定了版本：清晰度与字幕由版本精确限定，不再按偏好分档
        let version = sub.pinned_version.as_deref().and_then(rules::VersionPin::parse);
        if let Some(version) = version {
            return Ok(Prefs {
                resolution: Resolution::Any,
                subtitle: SubtitleLanguage::Any,
                group: sub.group_name.clone(),
                version: Some(version),
                include: rules::words(&sub.include_words),
                include_any: sub.include_any,
                exclude: rules::words(&format!("{}\n{}", sub.exclude_words, s.exclude_words)),
                resolution_fallback: Vec::new(),
                subtitle_fallback: Vec::new(),
                wait: Duration::minutes(i64::from(s.wait_minutes)),
                completed: is_completed(air_date.as_deref(), eps, ended_at, Utc::now()),
                total_eps: eps.and_then(|e| u32::try_from(e).ok()),
            });
        }
        // 降级顺序只用全局设置：单部番指定了清晰度或字幕时只要指定的那一个
        let resolution_fallback = if sub.resolution.is_some() {
            Vec::new()
        } else {
            s.resolution_fallback.iter().filter(|r| **r != resolution).filter_map(|r| r.as_str()).collect()
        };
        let subtitle_fallback = if sub.subtitle.is_some() {
            Vec::new()
        } else {
            let mut list: Vec<&'static str> = s.subtitle_fallback.iter().map(|f| f.as_str()).collect();
            if s.allow_unknown_subtitle && !list.contains(&"unknown") {
                list.push("unknown");
            }
            list
        };
        let prefs = Prefs {
            resolution,
            subtitle,
            group: sub.group_name.clone(),
            version: None,
            include: rules::words(&sub.include_words),
            include_any: sub.include_any,
            exclude: rules::words(&format!("{}\n{}", sub.exclude_words, settings.subscription.exclude_words)),
            resolution_fallback,
            subtitle_fallback,
            wait: Duration::minutes(i64::from(settings.subscription.wait_minutes)),
            completed: is_completed(air_date.as_deref(), eps, ended_at, Utc::now()),
            total_eps: eps.and_then(|e| u32::try_from(e).ok()),
        };
        Ok(prefs.with_downgrade(&sub.downgrade_tiers()))
    }

    /// 为缺失的集数自动选择资源（不受资源列表的展示上限影响）。
    pub async fn auto_select(&self, sub: &Subscription, settings: &Settings) -> AppResult<usize> {
        self.select_missing(sub, settings, None).await
    }

    // A completed comparison must not requeue older failed episodes in a long series.
    pub(super) async fn select_missing(&self, sub: &Subscription, settings: &Settings, episode: Option<i64>) -> AppResult<usize> {
        // 草稿只供用户挑选字幕组，确认前不下载；在线追番模式不自动选版（已有选择保留）
        if sub.draft || settings.general.watch_mode == crate::config::WatchMode::Online || !self.range_allows_auto(sub.id).await? {
            return Ok(0);
        }
        let prefs = self.prefs(sub, settings).await?;
        // 读取已选状态与写入新选择在同一个写事务里，避免与手动选源、洗版交错时同一集选出两个版本
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let rows: Vec<ReleaseView> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {RELEASE_COLUMNS} FROM release WHERE subscription_id = ? AND episode_pending = 0 AND status IN ('available', 'selected')"
        )))
        .bind(sub.id)
        .fetch_all(&mut *tx)
        .await?;
        let have: Vec<(i64,)> = sqlx::query_as("SELECT DISTINCT episode FROM media_file WHERE anime_id = ? AND missing = 0 AND episode IS NOT NULL")
            .bind(sub.anime_id)
            .fetch_all(&mut *tx)
            .await?;
        let chosen = chosen_ranges(sub, &rows, &have);
        let candidates: Vec<Candidate> = rows
            .iter()
            .filter(|r| r.status == "available" && r.trusted && (episode.is_none() || r.episode == episode && !r.is_batch))
            .map(candidate)
            .collect();
        let picks = rules::select_with(&prefs, &candidates, &chosen, Utc::now(), |group| {
            self.speeds(sub, settings, super::speed::Kind::New, group)
        });
        for pick in &picks {
            sqlx::query("UPDATE release SET status = 'selected', select_reason = ? WHERE id = ? AND status = 'available'")
                .bind(&pick.reason)
                .bind(pick.id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(picks.len())
    }

    /// 追番后首次搜索完：`needed` 里（已播出、要追、还没有版本的集）按当前要求自动选集选不上的集中，
    /// 有哪些接受降级后能选上，以及需要接受哪些降级档位。是否选得上直接用 [`rules::select`] 判断（不计等待窗口），
    /// 与实际自动选集同口径。没有能补上的集，或指定了版本、清晰度、字幕时为 None。
    pub async fn downgrade_offer(&self, sub: &Subscription, settings: &Settings, needed: &[i64]) -> AppResult<Option<DowngradeOffer>> {
        // 指定了版本，或单独指定了清晰度、字幕：用户明确只要这一种，不劝降级
        if sub.pinned_version.is_some() || sub.resolution.is_some() || sub.subtitle.is_some() || needed.is_empty() {
            return Ok(None);
        }
        let prefs = Prefs {
            wait: Duration::zero(),
            ..self.prefs(sub, settings).await?
        };
        let rows: Vec<ReleaseView> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {RELEASE_COLUMNS} FROM release WHERE subscription_id = ? AND episode_pending = 0 AND status IN ('available', 'selected')"
        )))
        .bind(sub.id)
        .fetch_all(self.db)
        .await?;
        let have: Vec<(i64,)> = sqlx::query_as("SELECT DISTINCT episode FROM media_file WHERE anime_id = ? AND missing = 0 AND episode IS NOT NULL")
            .bind(sub.anime_id)
            .fetch_all(self.db)
            .await?;
        let chosen = chosen_ranges(sub, &rows, &have);
        let candidates: Vec<Candidate> = rows.iter().filter(|r| r.status == "available" && r.trusted).map(candidate).collect();
        // 与自动选集同一套规则（不计等待窗口）：按某组要求会选上哪些集
        let picked = |p: &Prefs| -> BTreeSet<i64> {
            let ids: HashSet<i64> = rules::select(p, &candidates, &chosen, Utc::now()).into_iter().map(|s| s.id).collect();
            candidates
                .iter()
                .filter(|c| ids.contains(&c.id))
                .filter_map(|c| Some((i64::from(c.episode?), i64::from(c.ep_to.or(c.episode)?))))
                .flat_map(|(a, b)| a..=b)
                .collect()
        };
        let strict = picked(&prefs);
        let missing: Vec<i64> = needed.iter().copied().filter(|e| !strict.contains(e)).collect();
        // 每集取需要档位最少的单集版本（字幕降级优先于清晰度降级），合并成一组档位
        let mut tiers: Vec<&'static str> = Vec::new();
        for &e in &missing {
            let best = candidates
                .iter()
                .filter(|c| !c.is_batch && c.episode.is_some_and(|x| i64::from(x) == e))
                .filter_map(|c| rules::missing_tiers(&prefs, c))
                .min_by_key(|need| (need.len(), need.iter().any(|t| t.ends_with('p')), need.contains(&"unknown")));
            for tier in best.into_iter().flatten() {
                if !tiers.contains(&tier) {
                    tiers.push(tier);
                }
            }
        }
        if tiers.is_empty() {
            return Ok(None);
        }
        let relaxed = picked(&prefs.clone().with_downgrade(&tiers));
        let fillable: Vec<i64> = missing.iter().copied().filter(|e| relaxed.contains(e)).collect();
        if fillable.is_empty() {
            return Ok(None);
        }
        Ok(Some(DowngradeOffer {
            needed: needed.len(),
            missing,
            fillable,
            tiers: tiers.into_iter().map(str::to_owned).collect(),
        }))
    }

    /// 接受降级档位（与已接受的合并），之后由调用方重新选集
    pub async fn accept_downgrade(&self, id: i64, tiers: &[String]) -> AppResult<()> {
        let sub = self.get(id).await?;
        let mut list = sub.downgrade_tiers();
        for tier in parse_tiers(&tiers.join(","))? {
            if !list.contains(&tier) {
                list.push(tier);
            }
        }
        sqlx::query("UPDATE subscription SET accepted_downgrade = ? WHERE id = ?")
            .bind(join_tiers(&list))
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 下载停滞或种子坏了的版本该换成什么：单集按 [`rules::replacement`] 挑同一集符合要求的替代版本，
    /// 找不到就返回 `Keep`，继续下载原版本。合集已有进度时不换，没有进度时放弃后按正常规则重选。
    ///
    /// 下载停滞（[`SwitchMode::Stalled`]）每集只换一次：这一集已有换源选上的版本就不再换。
    /// 坏种与并行中零进度来源的轮换不受次数限制，也不占这一次；已试过的版本资源已忽略，不会再选。
    pub async fn switch_target(&self, sub: &Subscription, settings: &Settings, release_id: i64, downloaded: i64, mode: SwitchMode) -> AppResult<Switch> {
        let Some(stuck) = sqlx::query_as::<_, ReleaseView>(sqlx::AssertSqlSafe(format!("SELECT {RELEASE_COLUMNS} FROM release WHERE id = ?")))
            .bind(release_id)
            .fetch_optional(self.db)
            .await?
        else {
            return Ok(Switch::Keep);
        };
        if stuck.episode_pending
            || stuck.locked && mode != SwitchMode::BadTorrent
            || sub.draft
            || sub.status != "active"
            || !self.range_allows_auto(sub.id).await?
        {
            return Ok(Switch::Keep);
        }
        let episode = stuck.episode.and_then(|e| u32::try_from(e).ok());
        let (true, Some(episode)) = (!stuck.is_batch, episode) else {
            return Ok(if downloaded == 0 { Switch::Reselect } else { Switch::Keep });
        };
        if stuck.status != "selected" {
            return Ok(Switch::Keep);
        }
        if mode == SwitchMode::Stalled {
            // 旧版本的换源理由为「降级换源」，一并计入
            let (switched,): (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM release WHERE subscription_id = ? AND episode = ? AND is_batch = 0
                 AND (select_reason LIKE '换源%' OR select_reason LIKE '降级换源%')",
            )
            .bind(sub.id)
            .bind(i64::from(episode))
            .fetch_one(self.db)
            .await?;
            if switched > 0 {
                return Ok(Switch::Keep);
            }
        }
        let rows: Vec<ReleaseView> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {RELEASE_COLUMNS} FROM release WHERE subscription_id = ? AND episode_pending = 0 AND id <> ?
             AND ((status = 'available' AND trusted = 1 AND is_batch = 0 AND episode = ?
                   AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.info_hash = release.info_hash)) OR status = 'selected')"
        )))
        .bind(sub.id)
        .bind(release_id)
        .bind(i64::from(episode))
        .fetch_all(self.db)
        .await?;
        // 同组连贯：其他集最常用的字幕组
        let mut groups: HashMap<&str, usize> = HashMap::new();
        for g in rows.iter().filter(|r| r.status == "selected").filter_map(|r| r.group_name.as_deref()) {
            *groups.entry(g).or_default() += 1;
        }
        let continuity = groups.into_iter().max_by_key(|(g, n)| (*n, std::cmp::Reverse(*g))).map(|(g, _)| g);
        let candidates: Vec<Candidate> = rows.iter().filter(|r| r.status == "available").map(candidate).collect();
        let prefs = self.prefs(sub, settings).await?;
        let eligible = rules::alternatives(&prefs, &candidate(&stuck), &candidates);
        let Some(speeds) = self.speeds(sub, settings, super::speed::Kind::Switch(release_id, mode == SwitchMode::BadTorrent), &eligible) else {
            return Ok(Switch::Testing);
        };
        let current_speed = if mode == SwitchMode::Stalled && !speeds.is_empty() {
            sqlx::query_scalar::<_, i64>("SELECT COALESCE(MAX(dl_speed),0) FROM download_task WHERE release_id = ? AND state = 'downloading'")
                .bind(release_id)
                .fetch_one(self.db)
                .await?
        } else {
            0
        };
        Ok(match rules::replacement(&prefs, &eligible, continuity, &speeds) {
            Some(pick) if speeds.get(&pick.id).is_some_and(|s| s.rate <= current_speed) => Switch::Keep,
            Some(pick) => Switch::To {
                release: pick.id,
                reason: match mode {
                    SwitchMode::Stalled => pick.reason,
                    SwitchMode::BadTorrent => pick.reason.replacen("换源", "坏种换源", 1),
                    SwitchMode::DeadSource => pick.reason.replacen("换源", "零进度换源", 1),
                },
            },
            None => Switch::Keep,
        })
    }

    /// 洗版：一周内发布、尚未观看、非手动选择的单集，出现其他字幕组明显更好的版本时替换（同组修正版不洗）。
    /// 每集最多洗版一次（从降级档位洗回不计）。返回被替换且未完成的下载任务 ID，由调用方立即移除；
    /// 已完成的旧任务标记 `replaced_by`，新版本整理入库（旧文件移入回收站）后再移除。
    pub async fn upgrade(&self, sub: &Subscription, settings: &Settings) -> AppResult<(usize, Vec<i64>)> {
        self.upgrade_selected(sub, settings, None).await
    }

    pub(super) async fn upgrade_selected(&self, sub: &Subscription, settings: &Settings, release: Option<i64>) -> AppResult<(usize, Vec<i64>)> {
        if settings.general.watch_mode == crate::config::WatchMode::Online || !self.range_allows_auto(sub.id).await? {
            return Ok((0, Vec::new()));
        }
        let since = (Utc::now() - chrono::Duration::days(UPGRADE_DAYS)).to_rfc3339();
        let current: Vec<ReleaseView> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {RELEASE_COLUMNS} FROM release r WHERE r.subscription_id = ? AND r.status = 'selected' AND r.locked = 0
             AND r.episode_pending = 0 AND r.episode_confirmed = 0 AND r.is_batch = 0 AND r.episode IS NOT NULL AND r.published_at >= ?
             AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.racing=1 AND t.replaced_by=r.id AND t.completed_at IS NULL)
             AND NOT EXISTS (SELECT 1 FROM media_file m JOIN playback_history h ON h.media_file_id = m.id
                             WHERE m.anime_id = ? AND m.episode = r.episode AND (h.finished = 1 OR h.position > 5))"
        )))
        .bind(sub.id)
        .bind(&since)
        .bind(sub.anime_id)
        .fetch_all(self.db)
        .await?;
        if current.is_empty() {
            return Ok((0, Vec::new()));
        }
        let pool: Vec<Candidate> = sqlx::query_as::<_, ReleaseView>(sqlx::AssertSqlSafe(format!(
            "SELECT {RELEASE_COLUMNS} FROM release WHERE subscription_id = ? AND status = 'available' AND trusted = 1 AND is_batch = 0 AND episode_pending = 0"
        )))
        .bind(sub.id)
        .fetch_all(self.db)
        .await?
        .iter()
        .map(candidate)
        .collect();
        let prefs = self.prefs(sub, settings).await?;
        let mut count = 0;
        let mut tasks = Vec::new();
        for r in current.iter().filter(|r| release.is_none_or(|id| id == r.id)) {
            let (washed,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM release WHERE subscription_id = ? AND episode = ? AND select_reason LIKE '洗版%'")
                .bind(sub.id)
                .bind(r.episode)
                .fetch_one(self.db)
                .await?;
            // 降级选用的版本可以一直洗回更靠前的档位（档位只会前进，不会来回洗）
            let cur = candidate(r);
            let Some(pick) = rules::upgrade_with(&prefs, &cur, &pool, washed == 0 || rules::degraded(&prefs, &cur), |group| {
                self.speeds(sub, settings, super::speed::Kind::Upgrade(r.id), group)
            }) else {
                continue;
            };
            let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
            // 两边都要确实改到（并发刷新时可能已被处理），否则整体放弃，避免这一集落空
            let old = sqlx::query("UPDATE release SET status = 'ignored' WHERE id = ? AND status = 'selected' AND locked = 0 AND episode_pending = 0 AND episode_confirmed = 0 AND episode IS ?")
                .bind(r.id)
                .bind(r.episode)
                .execute(&mut *tx)
                .await?;
            let new = sqlx::query(
                "UPDATE release SET status = 'selected', select_reason = ? WHERE id = ? AND status = 'available' AND episode_pending = 0 AND episode IS ?",
            )
            .bind(&pick.reason)
            .bind(pick.id)
            .bind(r.episode)
            .execute(&mut *tx)
            .await?;
            if old.rows_affected() != 1 || new.rows_affected() != 1 {
                tx.rollback().await?;
                continue;
            }
            // 未完成的旧任务立即移除；已完成的保留到新版本整理入库后再移除，期间媒体库始终有一份可看
            let ids: Vec<(i64,)> = sqlx::query_as("SELECT id FROM download_task WHERE release_id = ? AND completed_at IS NULL")
                .bind(r.id)
                .fetch_all(&mut *tx)
                .await?;
            mark_replaced(&mut tx, r.id, pick.id).await?;
            tx.commit().await?;
            tracing::info!(subscription = sub.id, episode = r.episode, from = r.id, to = pick.id, reason = %pick.reason, "洗版");
            tasks.extend(ids.into_iter().map(|(i,)| i));
            count += 1;
        }
        Ok((count, tasks))
    }

    /// 偏好变化后重新评估：尚未开始下载的自动选择退回候选，再按新偏好选择。
    /// 已开始下载或已完成的集保持不变（避免浪费已下载的数据），手动选择的版本也不变。
    pub async fn reevaluate(&self, id: i64, settings: &Settings) -> AppResult<usize> {
        let sub = self.get(id).await?;
        // 在线追番模式：保留既有选择与已排队任务，切回资源库模式后整体重评
        if settings.general.watch_mode == crate::config::WatchMode::Online {
            return Ok(0);
        }
        let pending = "SELECT r.id FROM release r WHERE r.subscription_id = ? AND r.status = 'selected' AND r.locked = 0
             AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.release_id = r.id AND (t.attempts > 0 OR t.state <> 'queued'))";
        let mut tx = self.db.begin().await?;
        sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM download_task WHERE release_id IN ({pending})")))
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE release SET status = 'available', select_reason = NULL WHERE id IN ({pending})"
        )))
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if sub.status != "active" {
            return Ok(0);
        }
        self.auto_select(&sub, settings).await
    }

    /// 重置一集的选源：这一集的单集版本恢复为未选择（清除选择原因、换源与降级记录、锁定），
    /// 仍有下载任务（例如已完成）的版本除外。调用方应先移除这一集未完成的下载任务，再重新自动选择。
    pub async fn reset_episode(&self, subscription_id: i64, episode: i64) -> AppResult<u64> {
        let done = sqlx::query(
            "UPDATE release SET status = 'available', select_reason = NULL, locked = 0
             WHERE subscription_id = ? AND episode = ? AND is_batch = 0 AND COALESCE(ep_to, episode) = episode
               AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.release_id = release.id)",
        )
        .bind(subscription_id)
        .bind(episode)
        .execute(self.db)
        .await?;
        Ok(done.rows_affected())
    }

    /// 手动「改用此版本」：选中并锁定该资源；同集的其他已选版本改为忽略。
    /// 返回被替换版本的下载任务 ID（由调用方从下载内核中移除未完成的任务）。
    pub async fn choose_release(&self, release_id: i64, episode: Option<i64>) -> AppResult<Vec<i64>> {
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let (sub_id, first, end, alternate, alternate_end, pending): (i64, Option<i64>, Option<i64>, Option<i64>, Option<i64>, bool) =
            sqlx::query_as("SELECT subscription_id, episode, ep_to, alternate_episode, alternate_ep_to, episode_pending FROM release WHERE id = ?")
                .bind(release_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AppError::NotFound)?;
        let (from, end) = match (pending, episode) {
            (false, None) => (first, end),
            (true, Some(ep)) if first == Some(ep) => (first, end),
            (true, Some(ep)) if alternate == Some(ep) => (alternate, alternate_end),
            _ => return Err(AppError::validation_t("release", "confirmEpisode", &[], "请确认该资源的本季集号")),
        };
        let Some(from) = from else {
            return Err(AppError::validation_t("release", "episodeUnknown", &[], "无法识别该资源的集数，不能用于替换"));
        };
        let to = end.unwrap_or(from);
        if pending {
            sqlx::query(
                "UPDATE release SET episode = ?, ep_to = ?, alternate_episode = NULL, alternate_ep_to = NULL,
                episode_pending = 0, episode_confirmed = 1, parser_version = ? WHERE id = ?",
            )
            .bind(from)
            .bind(end)
            .bind(PARSER_VERSION)
            .bind(release_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE download_task SET episode = ?, organized = CASE WHEN organize_error IS NOT NULL THEN 0 ELSE organized END
                WHERE release_id = ? AND NOT EXISTS (SELECT 1 FROM media_file WHERE task_id = download_task.id)",
            )
            .bind(from)
            .bind(release_id)
            .execute(&mut *tx)
            .await?;
        }
        let overlapping: Vec<(i64,)> = sqlx::query_as(
            "SELECT id FROM release WHERE subscription_id = ? AND id <> ? AND status = 'selected' AND episode IS NOT NULL AND episode_pending = 0
             AND episode <= ? AND COALESCE(ep_to, episode) >= ?",
        )
        .bind(sub_id)
        .bind(release_id)
        .bind(to)
        .bind(from)
        .fetch_all(&mut *tx)
        .await?;
        let mut tasks = Vec::new();
        // 改回曾被替换的版本：撤销它的待清理标记，并行换源中的旧任务转为正常任务
        sqlx::query("UPDATE download_task SET replaced_by = NULL, racing = 0 WHERE release_id = ?")
            .bind(release_id)
            .execute(&mut *tx)
            .await?;
        for (rid,) in &overlapping {
            sqlx::query("UPDATE release SET status = 'ignored', locked = 0 WHERE id = ?")
                .bind(rid)
                .execute(&mut *tx)
                .await?;
            let ids: Vec<(i64,)> = sqlx::query_as("SELECT id FROM download_task WHERE release_id = ? AND completed_at IS NULL")
                .bind(rid)
                .fetch_all(&mut *tx)
                .await?;
            tasks.extend(ids.into_iter().map(|(i,)| i));
            // 与被替换版本并行下载的旧任务：手动指定了版本，不再保留
            let racers: Vec<(i64,)> = sqlx::query_as("SELECT id FROM download_task WHERE racing = 1 AND replaced_by = ? AND completed_at IS NULL")
                .bind(rid)
                .fetch_all(&mut *tx)
                .await?;
            tasks.extend(racers.into_iter().map(|(i,)| i));
            mark_replaced(&mut tx, *rid, release_id).await?;
        }
        sqlx::query("UPDATE release SET status = 'selected', locked = 1, select_reason = '手动选择' WHERE id = ?")
            .bind(release_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(tasks)
    }

    /// 某部番的字幕组概况（字幕组下拉框）
    pub async fn groups(&self, subscription_id: i64) -> AppResult<Vec<GroupSummary>> {
        let rows: Vec<groups::GroupRow> = sqlx::query_as(
            "SELECT group_name, episode, ep_to, published_at, resolution, subtitle, sub_format, is_batch, episode_pending FROM release
             WHERE subscription_id = ? AND group_name IS NOT NULL AND group_name <> '' AND trusted = 1",
        )
        .bind(subscription_id)
        .fetch_all(self.db)
        .await?;
        Ok(groups::summarize(&rows))
    }

    /// 已追番剧的开播月份（前后各多取一个月）：补充数据按开播月份分文件，窗口外的老番也要读到
    pub async fn air_months(&self) -> AppResult<Vec<(i32, u32)>> {
        let rows: Vec<(String,)> =
            sqlx::query_as("SELECT DISTINCT a.air_date FROM subscription s JOIN anime a ON a.id = s.anime_id WHERE a.air_date IS NOT NULL")
                .fetch_all(self.db)
                .await?;
        let mut out = Vec::new();
        for date in rows.iter().filter_map(|(d,)| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) {
            let n = date.year() * 12 + date.month0() as i32;
            for m in [n - 1, n, n + 1] {
                let month = (m.div_euclid(12), m.rem_euclid(12) as u32 + 1);
                if !out.contains(&month) {
                    out.push(month);
                }
            }
        }
        Ok(out)
    }

    /// 进行中的订阅及决定检查节奏所需的信息
    pub async fn poll_infos(&self) -> AppResult<Vec<crate::scheduler::cadence::PollInfo>> {
        type Row = (i64, Option<String>, Option<String>, Option<i64>, Option<i64>, Option<i64>, Option<i64>, String);
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT s.id, s.last_checked_at, a.air_date, a.eps, a.ended_at, a.weekly_at, s.start_episode, s.skipped_episodes || ',' || s.local_skipped
             FROM subscription s JOIN anime a ON a.id = s.anime_id
             WHERE s.status = 'active' AND s.draft = 0 ORDER BY s.id",
        )
        .fetch_all(self.db)
        .await?;
        let ranges: Vec<(i64, i64, Option<i64>)> = sqlx::query_as(
            "SELECT r.subscription_id, r.episode, r.ep_to FROM release r JOIN subscription s ON s.id = r.subscription_id
             WHERE s.status = 'active' AND s.draft = 0 AND r.status = 'selected' AND r.episode IS NOT NULL AND r.episode_pending = 0",
        )
        .fetch_all(self.db)
        .await?;
        let mut selected: std::collections::HashMap<i64, std::collections::BTreeSet<i64>> = std::collections::HashMap::new();
        for (sub, from, to) in ranges {
            selected.entry(sub).or_default().extend(from..=to.unwrap_or(from).min(from + 500));
        }
        Ok(rows
            .into_iter()
            .map(|(id, checked, air_date, eps, end, weekly, start, skipped)| {
                // 不追的集也算「已选好」：完结后只剩它们没选时按已选齐的节奏检查
                let mut chosen = selected.remove(&id).unwrap_or_default();
                let cap = eps.unwrap_or(0).clamp(0, MAX_EPISODE);
                chosen.extend(1..start.unwrap_or(1).min(cap + 1));
                chosen.extend(episode_set(&skipped).unwrap_or_default().into_iter().filter(|e| *e <= cap));
                (id, checked, air_date, eps, end, weekly, chosen.len())
            })
            .map(|(id, checked, air_date, eps, end, weekly, chosen)| crate::scheduler::cadence::PollInfo {
                id,
                // SQLite 的 CURRENT_TIMESTAMP 是 UTC
                last_checked: checked
                    .as_deref()
                    .and_then(|t| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S").ok())
                    .map(|t| t.and_utc()),
                air_date: air_date.as_deref().and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
                eps,
                selected: i64::try_from(chosen).unwrap_or(i64::MAX),
                end,
                weekly,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database;

    #[test]
    fn hints_add_site_search_terms_and_traditional_title() {
        use crate::providers::bangumi_data::SearchDialect;
        let topics = Site {
            id: "a".into(),
            name: "a".into(),
            kind: SiteKind::Search,
            url: "https://a.example.invalid/topics/rss/rss.xml?keyword={keyword}".into(),
            original_name: false,
            enabled: true,
        };
        let other = Site {
            url: "https://b.example.invalid/rss/search/{keyword}".into(),
            ..topics.clone()
        };
        let hints = Hints {
            terms: vec![(SearchDialect::Topics, "轉生 劍|魔劍".into())],
            hant: Some("轉生成為魔劍".into()),
            ..Hints::default()
        };
        // 适用的站点用整理好的搜索词，续作时代替系列名
        assert_eq!(
            hints.keywords(&topics, "转生就是剑 第二季", "", Some("转生就是剑")),
            vec!["转生就是剑 第二季", "轉生 劍|魔劍"]
        );
        // 其他站点：系列名照搜；繁体译名与简体名用字不同，另搜一次
        assert_eq!(
            hints.keywords(&other, "转生就是剑 第二季", "", Some("转生就是剑")),
            vec!["转生就是剑 第二季", "转生就是剑", "轉生成為魔劍"]
        );
        // 繁体名只是简体名的繁体写法：不重复搜索
        let same = Hints {
            hant: Some("轉生就是劍 第二季".into()),
            ..Hints::default()
        };
        assert_eq!(same.keywords(&other, "转生就是剑 第二季", "", None), vec!["转生就是剑 第二季"]);
        // 没有补充数据：与原来完全一样
        assert_eq!(Hints::default().keywords(&topics, "芙莉莲", "", None), vec!["芙莉莲"]);
    }

    #[test]
    fn sequels_only_use_aliases_with_season_markers() {
        let aliases = "轉生就是劍\n转生成为魔剑 第二季\nTensei Shitara Ken Deshita 2nd Season";
        assert_eq!(subject_aliases(aliases.lines(), 0, &["转生就是剑"]).len(), 3);
        assert_eq!(
            subject_aliases(aliases.lines(), 0, &["转生就是剑 第二季"]),
            vec!["转生成为魔剑 第二季", "Tensei Shitara Ken Deshita 2nd Season"]
        );
        assert_eq!(subject_aliases(aliases.lines(), 12, &["转生就是剑"]).len(), 2, "章节推算出偏移的也算续作");
    }

    #[test]
    fn aliases_come_from_confirmed_titles() {
        let a = title_aliases("[喵萌奶茶屋] 葬送的芙莉蓮 / Sousou no Frieren [29][1080p][繁日雙語]");
        assert!(a.iter().any(|x| x == "葬送的芙莉蓮"), "{a:?}");
        assert!(a.iter().any(|x| x == "Sousou no Frieren"), "{a:?}");
        // 罗马音写法的资源可借此确认
        let names = ["葬送的芙莉莲", a[0].as_str(), a[1].as_str()];
        assert_eq!(release_title_match("[SubsPlease] Sousou no Frieren - 38 (1080p)", &names), TitleMatch::Exact);
        assert_eq!(release_title_match("[SubsPlease] Sousou no Frieren S2 - 05 (1080p)", &names), TitleMatch::No);
    }

    fn item(title: &str, published: &str) -> FeedItem {
        FeedItem {
            guid: title.into(),
            title: title.into(),
            link: None,
            torrent_url: "magnet:?xt=urn:btih:x".into(),
            seeds: None,
            leechers: None,
            info_hash: None,
            size: None,
            published_at: chrono::DateTime::parse_from_rfc3339(published).ok().map(|d| d.with_timezone(&Utc)),
            bgm_id: None,
        }
    }

    /// 偏移恰为 4 的周更番：两种解释的播出日正好相差 28 天，当天发布也算系列编号的证据
    #[test]
    fn series_numbered_group_found_at_exactly_28_days() {
        let numbering = Numbering {
            offset: Some(4),
            total: Some(16),
            season: Some(2),
        };
        let start = NaiveDate::from_ymd_opt(2026, 10, 3).unwrap();
        let chapters: Vec<Episode> = (1..=12)
            .map(|n| Episode {
                id: n,
                sort: (n + 4) as f64,
                ep: Some(n as f64),
                name: String::new(),
                name_cn: String::new(),
                airdate: Some((start + Duration::weeks(n - 1)).format("%Y-%m-%d").to_string()),
                duration: None,
            })
            .collect();
        let items = [item("[系列组] 番剧 [05][1080p]", "2026-10-03T12:00:00Z")];
        assert!(series_numbered_groups(&items, numbering, &chapters).contains("系列组"));
    }

    /// 光阴之外 第二季：蜜柑没有番剧页，GM-Team 按系列绝对集号发布（第二季第 1 集写作 [27]），单集与合集混发
    #[test]
    fn series_numbered_group_releases_match_sequel() {
        let numbering = Numbering {
            offset: Some(26),
            total: Some(52),
            season: Some(2),
        };
        let start = NaiveDate::from_ymd_opt(2026, 6, 21).unwrap();
        let chapters: Vec<Episode> = (1..=52)
            .map(|n| Episode {
                id: n,
                sort: (n + 26) as f64,
                ep: Some(n as f64),
                name: String::new(),
                name_cn: String::new(),
                airdate: Some((start + Duration::weeks(n - 1)).format("%Y-%m-%d").to_string()),
                duration: None,
            })
            .collect();
        let t = |ep: &str, suffix: &str| format!("[GM-Team][国漫][光阴之外][Beyond Time's Gaze][2025][{ep}][GB][4K HEVC 10Bit]{suffix}");
        let items = [
            item(&t("49-50", ""), "2026-11-30T14:04:37Z"),
            item(&t("45-48", ""), "2026-11-14T01:41:42Z"),
            item(&t("40", ""), "2026-09-19T06:33:56Z"),
            item(&t("28", ""), "2026-06-27T10:02:34Z"),
            item(&t("27", ""), "2026-06-20T09:16:09Z"),
            item(&t("26", ""), "2026-06-13T10:01:17Z"),
            item(&t("23-25", ""), "2026-06-08T03:47:23Z"),
            item(&t("09-22", ".torrent"), "2026-05-16T16:50:22Z"),
            item(&t("01-08", ""), "2026-02-08T04:16:00Z"),
        ];
        let groups = series_numbered_groups(&items, numbering, &chapters);
        assert!(groups.contains("GM-Team"));
        // 按本季编号的组超前点播提前两周发布：不算系列编号的证据
        let early = [item("[本季组] 光阴之外 [30][1080p]", "2026-12-27T12:00:00Z")];
        assert!(series_numbered_groups(&early, numbering, &chapters).is_empty());
        // 跨两季的合集含本季集数，不当作前一季丢弃
        assert!(!earlier_season_of_series_group(&t("23-30", ""), numbering, &groups));

        let names = ["光阴之外 第二季", "光阴之外2", "光阴之外 第二季"];
        let span = SeasonSpan {
            offset: 26,
            eps: Some(52),
            air_date: Some(start),
        };
        let judge = |i: &FeedItem| {
            if earlier_season_of_series_group(&i.title, numbering, &groups) {
                TitleMatch::No
            } else {
                keyword_match(i, &names, &span)
            }
        };
        for i in &items[..5] {
            assert_eq!(judge(i), TitleMatch::Exact, "{}", i.title);
        }
        // 第一季的单集与合集
        for i in &items[5..] {
            assert_eq!(judge(i), TitleMatch::No, "{}", i.title);
        }
        // 同组按系列编号：合集与单集都换算成本季集号
        let f = release_fields(&items[0].title, numbering, true, None);
        assert_eq!((f.alternate_episode, f.alternate_ep_to), (Some(23), Some(24)));
        let f = release_fields(&items[2].title, numbering, true, None);
        assert_eq!(f.alternate_episode, Some(14));
    }

    #[test]
    fn single_episode_subject_takes_unnumbered_releases_as_episode_one() {
        let movie = Numbering {
            total: Some(1),
            ..Numbering::default()
        };
        for t in [
            "[EX8][哥斯拉：怪兽行星][2017][1080p][WEB][简体][x264]",
            "【喵萌奶茶屋】★剧场版★[青春猪头/笨蛋少年不会梦到怀梦美少女][1080p][简繁日外挂][Fin]",
            "[DBD-Raws][名侦探柯南/Detective Conan][剧场版][24][绯色的子弹][1080P][BDRip][HEVC-10bit][FLAC][MKV]",
            "[名侦探柯南剧场版][M25][万圣节的新娘][BDRip][无字幕][1080P][265][MP4]",
        ] {
            let f = release_fields(t, movie, false, None);
            assert_eq!((f.episode, f.ep_to, f.is_batch, f.episode_pending), (Some(1), None, false, false), "{t}");
        }
        // 明确写成合集的（两部剧场版合在一起）仍是合集；不止一集的番不猜
        let pack = release_fields(
            "【幻樱字幕组】【剧场版】【七人魔法使 悠久图书馆和炼金术少女+天空图书馆和真红的魔王】【1080P】【合集】",
            movie,
            false,
            None,
        );
        assert!(pack.is_batch && pack.episode.is_none());
        let tv = release_fields("[EX8][某番][1080p][简体]", Numbering { total: Some(12), ..movie }, false, None);
        assert_eq!(tv.episode, None);
        assert_eq!(
            release_fields("[G] 某番 [265][1080p]", Numbering { total: Some(500), ..movie }, false, None).episode,
            Some(265)
        );
    }

    #[test]
    fn sequels_only_take_aliases_with_season() {
        let batch = Batch {
            site: Some("page.example.invalid".into()),
            items: vec![
                item("[北宇治字幕组] 葬送的芙莉莲 / Sousou no Frieren [38][WebRip]", "2026-03-20T00:00:00Z"),
                item("[桜都字幕组] 葬送的芙莉莲 第二季 / Sousou no Frieren S2 [10][1080P]", "2026-03-20T00:00:00Z"),
            ],
            verified: true,
        };
        let s2 = ["葬送的芙莉莲 第二季", "葬送的芙莉莲 第二季", "葬送のフリーレン 第2期"];
        // 偏移推算失败（为 0）时，也按订阅番名自带的季数认定为续作
        for offset in [0, 28] {
            let aliases = confirmed_aliases(std::slice::from_ref(&batch), 515759, offset, &s2);
            assert!(!aliases.iter().any(|a| a == "葬送的芙莉莲" || a == "Sousou no Frieren"), "{aliases:?}");
            assert!(aliases.iter().any(|a| a.contains("第二季")), "{aliases:?}");
        }
        // 第一季订阅照常收录不写季数的写法
        let s1 = ["葬送的芙莉莲", "葬送的芙莉莲", "葬送のフリーレン"];
        assert!(
            confirmed_aliases(std::slice::from_ref(&batch), 400602, 0, &s1)
                .iter()
                .any(|a| a == "Sousou no Frieren")
        );
    }

    #[test]
    fn absolute_episode_numbers_decide_the_season() {
        let date = |d: &str| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok();
        // 第一季 28 集
        let s1 = SeasonSpan {
            offset: 0,
            eps: Some(28),
            air_date: date("2023-09-29"),
        };
        let s1_names = ["葬送的芙莉莲", "葬送のフリーレン"];
        let new = "2026-01-20T00:00:00Z";
        assert_eq!(keyword_match(&item("[组] 葬送的芙莉莲 [28][1080p]", new), &s1_names, &s1), TitleMatch::Exact);
        assert_eq!(
            keyword_match(&item("[组] 葬送的芙莉莲 [29][1080p]", new), &s1_names, &s1),
            TitleMatch::No,
            "第二季按绝对集数发布"
        );
        assert_eq!(
            keyword_match(&item("[组][葬送的芙莉莲][第29-38话][1080p][合集]", new), &s1_names, &s1),
            TitleMatch::No
        );
        assert_eq!(
            keyword_match(&item("[组] 葬送的芙莉莲 [01-28 Fin][1080p]", new), &s1_names, &s1),
            TitleMatch::Exact
        );

        // 第二季：系列第 29–38 集，2026-01 开播
        let s2 = SeasonSpan {
            offset: 28,
            eps: Some(10),
            air_date: date("2026-01-16"),
        };
        let s2_names = ["葬送的芙莉莲 第二季", "葬送のフリーレン 第2期"];
        assert_eq!(
            keyword_match(&item("[组] 葬送的芙莉莲 [38][1080p]", new), &s2_names, &s2),
            TitleMatch::Exact,
            "未写季数的绝对集数"
        );
        assert_eq!(
            keyword_match(&item("[组] 葬送的芙莉莲 [05][1080p]", new), &s2_names, &s2),
            TitleMatch::Likely,
            "本季开播后发布的相对集数：可能是前几季的后发资源，只入库不自动下载"
        );
        assert_eq!(
            keyword_match(&item("[组] 葬送的芙莉莲 [05][1080p]", "2023-11-01T00:00:00Z"), &s2_names, &s2),
            TitleMatch::No,
            "开播前发布的是第一季"
        );
        assert_eq!(
            keyword_match(&item("[组] 葬送的芙莉莲 [20][1080p]", new), &s2_names, &s2),
            TitleMatch::No,
            "第一季的集"
        );
        assert_eq!(
            keyword_match(&item("[组] 葬送的芙莉莲 第二季 [05][1080p]", new), &s2_names, &s2),
            TitleMatch::Exact
        );
        assert_eq!(keyword_match(&item("[组] 剧场版 葬送的芙莉莲 [01]", new), &s2_names, &s2), TitleMatch::No);
        // 用户把关键字改成不带季数的番名：第一季的旧资源同样排除
        let plain = ["葬送的芙莉莲"];
        assert_eq!(
            keyword_match(&item("[组] 葬送的芙莉莲 [12][1080p]", "2023-12-01T00:00:00Z"), &plain, &s2),
            TitleMatch::No
        );
        assert_eq!(keyword_match(&item("[组] 葬送的芙莉莲 [33][1080p]", new), &plain, &s2), TitleMatch::Exact);
        assert_eq!(
            keyword_match(&item("[组] 葬送的芙莉莲 BDRip 1080p", new), &plain, &s2),
            TitleMatch::Likely,
            "无集数的全集无法确认季度"
        );
        // 绝对集数入库时换算成本季集数
        assert_eq!(
            release_fields(
                "[组] 葬送的芙莉莲 [33][1080p]",
                Numbering {
                    offset: Some(28),
                    total: Some(10),
                    season: Some(2)
                },
                true,
                None
            )
            .episode,
            Some(5)
        );
    }

    #[test]
    fn duplicates_across_sites_are_merged() {
        let mut seen = Seen::default();
        seen.add("g1", Some("aa"), "【喵萌奶茶屋】[番名][01][1080p]", Some("site-a"));
        seen.add("g2", None, "[组B] 番名 - 02", Some("site-b"));
        // 同一种子
        assert_eq!(seen.find(Some("aa"), "完全不同的标题", Some("site-d")), Some("g1"));
        // 不同站点、标题相同（括号写法不同）、一方无哈希
        assert_eq!(seen.find(None, "[喵萌奶茶屋][番名][01][1080p]", Some("site-c")), Some("g1"));
        assert_eq!(seen.find(Some("bb"), "[组B] 番名 - 02", Some("site-c")), Some("g2"));
        // 哈希都已知且不同：是不同的种子
        assert_eq!(seen.find(Some("cc"), "【喵萌奶茶屋】[番名][01][1080p]", Some("site-c")), None);
        // 同一站点的同名资源（重新发布）不合并
        assert_eq!(seen.find(None, "[组B] 番名 - 02", Some("site-b")), None);
    }

    #[test]
    fn legacy_site_ids_still_match_duplicates_from_host_ids() {
        let mut seen = Seen::default();
        let site = Some("page.example.invalid:8443");
        seen.add("hashed", Some("aa"), "[组] 番名 - 01", Some("mikan"));
        seen.add("hashless", None, "[组] 番名 - 02", Some("mikan"));

        // 旧记录按哈希或标题命中，新条目可以沿用原记录的 GUID。
        assert_eq!(seen.find(Some("aa"), "改过的标题", site), Some("hashed"));
        assert_eq!(seen.find(None, "【组】番名 - 01", site), Some("hashed"));
        assert_eq!(seen.find(Some("bb"), "【组】番名 - 02", site), Some("hashless"));
        assert_eq!(seen.find(Some("bb"), "【组】番名 - 01", site), None);
    }

    fn anime(id: i64) -> AnimeSummary {
        AnimeSummary {
            id,
            name: "生徒会にも穴はある！".into(),
            name_cn: "学生会也有洞！".into(),
            cover: None,
            air_date: Some("2026-10-03".into()),
            air_weekday: Some(6),
            score: Some(7.8),
            rank: None,
            eps: Some(12),
            platform: Some("TV".into()),
            popularity: 0,
            airing: None,
        }
    }

    async fn setup() -> (tempfile::TempDir, SqlitePool, i64) {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        let svc = SubscriptionService::new(&db);
        svc.upsert_anime(&anime(1)).await.expect("anime");
        sqlx::query("INSERT INTO subscription (anime_id, keyword) VALUES (1, '学生会也有洞！')")
            .execute(&db)
            .await
            .expect("sub");
        (tmp, db, 1)
    }

    #[tokio::test]
    async fn online_deadline_keeps_fast_results_when_search_and_page_stall() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let (_tmp, db, _) = setup().await;
        let svc = SubscriptionService::new(&db);
        let http = crate::providers::http::Http::new(&Default::default(), db.clone()).unwrap();
        let search = SiteSearch::new(std::sync::Arc::new(http));
        let fast = TcpListener::bind("127.0.0.1:0").await.unwrap();
        // 保持监听但不应答，模拟搜索和番剧页都卡住。
        let slow = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site = |id: &str, listener: &TcpListener| Site {
            id: id.into(),
            name: id.into(),
            kind: SiteKind::Search,
            url: format!("http://{}/rss/search/{{keyword}}", listener.local_addr().unwrap()),
            original_name: false,
            enabled: true,
        };
        let quick = site("quick", &fast);
        let stalled = site("stalled", &slow);
        let page = Site {
            kind: SiteKind::BangumiPage,
            url: format!("http://{}", slow.local_addr().unwrap()),
            ..site("page", &slow)
        };
        let server = tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            for _ in 0..2 {
                let (mut stream, _) = fast.accept().await.unwrap();
                assert!(stream.read(&mut [0; 2048]).await.unwrap() > 0);
                let rss = r#"<rss><channel><item><title>Fixture - 01</title><enclosure url="https://example.org/1.torrent" type="application/x-bittorrent"/></item></channel></rss>"#;
                let response = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{rss}", rss.len());
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let mut sub = Subscription::transient(1, "Fixture");
        let hints = Hints::default();
        let quick_only = [&quick];
        let request = svc.fetch_sources(
            &search,
            &quick_only,
            &mut sub,
            ("", "Fixture"),
            &hints,
            Some(Instant::now() + std::time::Duration::from_secs(3)),
        );
        let (batches, failed) = tokio::time::timeout(std::time::Duration::from_secs(1), request).await.unwrap().unwrap();
        assert!(failed.is_empty());
        assert_eq!(batches.len(), 1);

        let deadline = Instant::now() + std::time::Duration::from_millis(500);
        let sites = [&page, &stalled, &quick];
        let request = svc.fetch_sources(&search, &sites, &mut sub, ("", "Fixture"), &hints, Some(deadline));
        let (batches, failed) = timeout_at(deadline + std::time::Duration::from_secs(1), request).await.unwrap().unwrap();
        server.await.unwrap();
        assert_eq!(failed, ["page", "stalled"]);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].site.as_deref(), Some("quick"));
        assert_eq!(batches[0].items[0].title, "Fixture - 01");
    }

    #[tokio::test]
    async fn online_search_reports_each_source_as_it_arrives() {
        use std::sync::{Arc, Mutex};
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let (_tmp, db, anime_id) = setup().await;
        let svc = SubscriptionService::new(&db);
        let http = Arc::new(crate::providers::http::Http::new(&Default::default(), db.clone()).unwrap());
        let search = SiteSearch::new(http.clone());
        let custom = CustomRss::new(http);
        // Bangumi 章节请求连到已关闭的端口，立即失败
        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
        let network = crate::config::NetworkSettings {
            bangumi_mirror: crate::config::BangumiMirror::Custom,
            bangumi_api_url: format!("http://{closed}"),
            ..Default::default()
        };
        let bangumi = Bangumi::new(Arc::new(crate::providers::http::Http::new(&network, db.clone()).unwrap()));
        let fast = TcpListener::bind("127.0.0.1:0").await.unwrap();
        // 保持监听但不应答，模拟一直没返回的站点
        let slow = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site = |id: &str, listener: &TcpListener| Site {
            id: id.into(),
            name: id.into(),
            kind: SiteKind::Search,
            url: format!("http://{}/rss/search/{{keyword}}", listener.local_addr().unwrap()),
            original_name: false,
            enabled: true,
        };
        let mut settings = Settings::default();
        settings.subscription.sites = vec![site("stalled", &slow), site("quick", &fast)];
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
        let seen: Arc<Mutex<Vec<OnlineSearch>>> = Arc::default();
        let log = seen.clone();
        let mut progress = move |s: &OnlineSearch| log.lock().unwrap().push(s.clone());
        let request = svc.online_search(&custom, &search, &bangumi, &settings, anime_id, &mut progress);
        // 卡住的站点要等到单站时限才返回：这里只看在此之前陆续交出的进度
        assert!(tokio::time::timeout(std::time::Duration::from_secs(2), request).await.is_err());
        drop(slow);
        let seen = seen.lock().unwrap();
        let first = seen.first().expect("开始时先交出一次进度");
        assert!(first.pending && first.sources.iter().all(|s| s.pending && !s.ok));
        let last = seen.last().unwrap();
        assert!(last.pending, "卡住的站点还没返回");
        let report = |id: &str| last.sources.iter().find(|s| s.site.as_deref() == Some(id)).unwrap();
        assert!(report("quick").ok && !report("quick").pending && report("quick").items == 1);
        assert!(report("stalled").pending && !report("stalled").ok);
        assert_eq!(
            last.sources.iter().map(|s| s.site.as_deref().unwrap()).collect::<Vec<_>>(),
            ["stalled", "quick"],
            "来源按设置顺序列出，与返回先后无关"
        );
    }

    /// 只写入原始字段，解析由 reparse() 完成（与真实流程一致）
    async fn insert(db: &SqlitePool, sub: i64, guid: &str, title: &str, at: &str) {
        sqlx::query("INSERT INTO release (subscription_id, guid, title, torrent_url, published_at) VALUES (?, ?, ?, 'https://x/a.torrent', ?)")
            .bind(sub)
            .bind(guid)
            .bind(title)
            .bind(at)
            .execute(db)
            .await
            .expect("insert");
        let svc = SubscriptionService::new(db);
        let s = svc.get(sub).await.expect("sub");
        svc.reparse(&s).await.expect("reparse");
    }

    fn quick_settings() -> Settings {
        let mut s = Settings::default();
        s.subscription.wait_minutes = 0;
        s
    }

    async fn selected(db: &SqlitePool, sub: i64) -> Vec<String> {
        let rows: Vec<(String,)> = sqlx::query_as("SELECT guid FROM release WHERE subscription_id = ? AND status = 'selected' ORDER BY guid")
            .bind(sub)
            .fetch_all(db)
            .await
            .expect("selected");
        rows.into_iter().map(|(g,)| g).collect()
    }

    #[test]
    fn episode_lists_parse_and_compress() {
        let set = episode_set("3, 7-9，12、 2~2").expect("parse");
        assert_eq!(set.iter().copied().collect::<Vec<_>>(), vec![2, 3, 7, 8, 9, 12]);
        assert_eq!(format_episode_set(&set), "2-3,7-9,12");
        assert!(episode_set("").expect("empty").is_empty());
        assert!(episode_set("0").is_err());
        assert!(episode_set("9-3").is_err());
        assert!(episode_set("abc").is_err());
        assert!(episode_set("1-99999").is_err());
    }

    #[test]
    fn episode_range_maps_to_start_and_skipped() {
        let r = |start, end| EpisodeRange { start, end };
        assert_eq!(r(1, None).to_fields().expect("all"), (None, String::new()));
        assert_eq!(r(1, Some(10)).to_fields().expect("first"), (None, format!("11-{MAX_EPISODE}")));
        assert_eq!(r(43, None).to_fields().expect("last"), (Some(43), String::new()));
        assert!(r(0, None).to_fields().is_err());
        assert!(r(10, Some(9)).to_fields().is_err());
    }

    #[test]
    fn aired_count_and_missing_episodes() {
        let mut a = anime(1); // 2026-10-03 开播，12 集
        let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).expect("t").with_timezone(&Utc);
        assert_eq!(aired_count(&a, at("2026-10-01T00:00:00Z")), Some(0));
        assert_eq!(aired_count(&a, at("2026-10-03T12:00:00Z")), Some(1));
        assert_eq!(aired_count(&a, at("2026-10-24T12:00:00Z")), Some(4));
        assert_eq!(aired_count(&a, at("2027-06-01T00:00:00Z")), Some(12), "已完结为总集数");
        // 有精确放送周期时按周期
        a.airing = Some(crate::providers::bangumi_data::Airing {
            start: at("2026-10-03T15:00:00Z").timestamp(),
            weekly: true,
            end: None,
        });
        assert_eq!(aired_count(&a, at("2026-10-03T12:00:00Z")), Some(0), "当天还没到播出时刻");
        a.air_date = None;
        a.airing = None;
        assert_eq!(aired_count(&a, at("2026-10-24T12:00:00Z")), None);

        let mut sub = Subscription {
            id: 1,
            anime_id: 1,
            status: "active".into(),
            feed_url: None,
            custom_feed_url: None,
            keyword: String::new(),
            group_name: None,
            resolution: None,
            subtitle: None,
            include_words: String::new(),
            exclude_words: String::new(),
            created_at: String::new(),
            last_checked_at: None,
            last_error: None,
            last_notice: None,
            episode_offset: None,
            auto_offset: None,
            legacy_auto_offset: 0,
            offset_source: None,
            offset_unresolved: false,
            start_episode: None,
            skipped_episodes: String::new(),
            include_any: false,
            archived_at: None,
            pinned_version: None,
            draft: false,
            accepted_downgrade: String::new(),
            range_confirmed: true,
            download_hold: false,
            local_skipped: String::new(),
        };
        let have: std::collections::BTreeSet<i64> = [1, 2, 4].into();
        assert_eq!(missing_episodes(&sub, 6, &have), vec![3, 5, 6]);
        sub.start_episode = Some(4);
        sub.skipped_episodes = "6".into();
        assert_eq!(missing_episodes(&sub, 6, &have), vec![5]);
        assert!(missing_episodes(&sub, 0, &have).is_empty());
        // 连续的跳过集合并成一段，选集时不逐集展开
        sub.skipped_episodes = "2,11-3000".into();
        assert_eq!(sub.skipped_ranges(), vec![(1, 3), (2, 2), (11, 3000)]);
    }

    #[tokio::test]
    async fn start_episode_and_skips_are_not_downloaded() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        let at = "2026-11-20T00:00:00+00:00";
        for ep in 1..=5 {
            insert(
                &db,
                id,
                &format!("e{ep}"),
                &format!("[LoliHouse] 学生会也有洞！ - {ep:02} [WebRip 1080p][简繁内封]"),
                at,
            )
            .await;
        }
        let patch = SubscriptionPatch {
            start_episode: Some(3),
            skipped_episodes: Some("4".into()),
            ..Default::default()
        };
        let view = svc.update(id, patch).await.expect("update");
        assert_eq!((view.subscription.start_episode, view.subscription.skipped_episodes.as_str()), (Some(3), "4"));
        svc.auto_select(&svc.get(id).await.expect("get"), &quick_settings()).await.expect("select");
        assert_eq!(selected(&db, id).await, vec!["e3", "e5"]);

        // 取消起始集与跳过后重新评估，补上之前的集
        let patch = SubscriptionPatch {
            start_episode: Some(0),
            skipped_episodes: Some(String::new()),
            ..Default::default()
        };
        svc.update(id, patch).await.expect("clear");
        svc.reevaluate(id, &quick_settings()).await.expect("reevaluate");
        assert_eq!(selected(&db, id).await, vec!["e1", "e2", "e3", "e4", "e5"]);

        let bad = SubscriptionPatch {
            skipped_episodes: Some("5-2".into()),
            ..Default::default()
        };
        assert!(svc.update(id, bad).await.is_err());
        let bad = SubscriptionPatch {
            exclude_words: Some("/(oops/".into()),
            ..Default::default()
        };
        assert!(svc.update(id, bad).await.is_err());
    }

    #[tokio::test]
    async fn global_exclude_words_and_regex_filter_releases() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        let at = "2026-11-20T00:00:00+00:00";
        insert(&db, id, "a", "[LoliHouse] 学生会也有洞！ - 01 [WebRip 1080p HEVC-10bit][简繁内封]", at).await;
        insert(&db, id, "b", "[LoliHouse] 学生会也有洞！ - 02 [WebRip 1080p HEVC-10bit][简繁内封]", at).await;
        insert(&db, id, "c", "[北宇治字幕组] 学生会也有洞！ [02][WebRip][1080p][AVC][简日内嵌]", at).await;
        let mut settings = quick_settings();
        settings.subscription.exclude_words = "/hevc-10bit/".into();
        svc.auto_select(&svc.get(id).await.expect("get"), &settings).await.expect("select");
        assert_eq!(selected(&db, id).await, vec!["c"], "全局排除词对所有订阅生效");
    }

    #[tokio::test]
    async fn archive_pauses_and_resume_clears_it() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        let v = svc
            .update(
                id,
                SubscriptionPatch {
                    archived: Some(true),
                    ..Default::default()
                },
            )
            .await
            .expect("archive");
        assert_eq!(v.subscription.status, "paused");
        assert!(v.subscription.archived_at.is_some());
        assert!(svc.poll_infos().await.expect("poll").is_empty(), "归档的订阅不检查");
        let v = svc
            .update(
                id,
                SubscriptionPatch {
                    status: Some("active".into()),
                    ..Default::default()
                },
            )
            .await
            .expect("resume");
        assert!(v.subscription.archived_at.is_none(), "恢复追番即取消归档");
        let v = svc
            .update(
                id,
                SubscriptionPatch {
                    archived: Some(true),
                    ..Default::default()
                },
            )
            .await
            .expect("archive");
        let v2 = svc
            .update(
                v.subscription.id,
                SubscriptionPatch {
                    archived: Some(false),
                    ..Default::default()
                },
            )
            .await
            .expect("unarchive");
        assert_eq!((v2.subscription.status.as_str(), v2.subscription.archived_at.is_none()), ("active", true));
    }

    /// 真实标题：同一集有简繁内封、简体内嵌、繁体内嵌、生肉、v2 等多个版本，只选一个
    #[tokio::test]
    async fn ambiguous_release_never_autoselects_or_upgrades_and_confirmation_survives_reparse() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        sqlx::query("UPDATE anime SET eps=13; UPDATE subscription SET auto_offset=12, offset_source='chain'")
            .execute(&db)
            .await
            .unwrap();
        let now = Utc::now().to_rfc3339();
        insert(&db, id, "original", "[G] 学生会也有洞！ S02E13 [1080p][简体]", &now).await;
        insert(&db, id, "ambiguous", "[G] 学生会也有洞！ [13v2][1080p][简体]", &now).await;
        let r = svc.releases(id).await.unwrap().into_iter().find(|r| r.episode_pending).unwrap();
        assert_eq!((r.episode, r.alternate_episode), (Some(13), Some(1)));
        assert!(r.trusted);

        let sub = svc.get(id).await.unwrap();
        assert_eq!(svc.auto_select(&sub, &quick_settings()).await.unwrap(), 1);
        assert_eq!(svc.upgrade(&sub, &quick_settings()).await.unwrap().0, 0);
        assert_eq!(selected(&db, id).await, vec!["original"]);
        assert!(svc.choose_release(r.id, None).await.is_err());
        assert!(svc.choose_release(r.id, Some(2)).await.is_err());
        svc.choose_release(r.id, Some(1)).await.unwrap();

        let sub = svc
            .update(
                id,
                SubscriptionPatch {
                    episode_offset: Some(0),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(sub.subscription.effective_offset(), Some(0));
        let r = svc.releases(id).await.unwrap().into_iter().find(|entry| entry.id == r.id).unwrap();
        assert_eq!(r.episode, Some(1));
        assert!(!r.episode_pending);
        assert!(r.locked);
        assert_eq!(r.status, "selected");
    }

    #[tokio::test]
    async fn series_numbered_group_adopts_absolute_numbers_for_singles_and_batches() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        sqlx::query("UPDATE anime SET eps=24; UPDATE subscription SET auto_offset=12, offset_source='direct'")
            .execute(&db)
            .await
            .unwrap();
        let now = Utc::now().to_rfc3339();
        insert(&db, id, "single", "[G] 学生会也有洞！ [15][1080p][简体]", &now).await;
        insert(&db, id, "batch", "[G] 学生会也有洞！ [13-14][1080p][简体]", &now).await;
        insert(&db, id, "other", "[H] 学生会也有洞！ [15][1080p][简体]", &now).await;
        insert(&db, id, "confirmed", "[G] 学生会也有洞！ [16][1080p][简体]", &now).await;
        let confirmed = svc.releases(id).await.unwrap().into_iter().find(|r| r.episode == Some(16)).unwrap();
        svc.choose_release(confirmed.id, Some(16)).await.unwrap();

        let groups = HashSet::from(["G".to_owned()]);
        assert_eq!(svc.adopt_series_numbering(id, &groups).await.unwrap(), 2);
        let releases = svc.releases(id).await.unwrap();
        let find = |title: &str| releases.iter().find(|r| r.title.contains(title)).unwrap();
        let single = find("[G] 学生会也有洞！ [15]");
        assert_eq!((single.episode, single.episode_pending), (Some(3), false));
        let batch = find("[13-14]");
        assert_eq!((batch.episode, batch.ep_to, batch.episode_pending), (Some(1), Some(2), false));
        // 其他字幕组、人工确认过的不动
        let other = find("[H]");
        assert_eq!((other.episode, other.episode_pending), (Some(15), true));
        assert_eq!(find("[16]").episode, Some(16));
    }

    #[tokio::test]
    async fn unknown_sequel_release_can_be_confirmed() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        sqlx::query("UPDATE subscription SET offset_unresolved=1").execute(&db).await.unwrap();
        insert(&db, id, "a", "[G] 学生会也有洞！ [05][1080p][简体]", &Utc::now().to_rfc3339()).await;
        let r = svc.releases(id).await.unwrap().pop().unwrap();
        assert!(r.episode_pending);
        assert_eq!((r.episode, r.alternate_episode), (Some(5), None));
        svc.choose_release(r.id, Some(5)).await.unwrap();
        let r = svc.releases(id).await.unwrap().pop().unwrap();
        assert!(!r.episode_pending && r.locked);
    }

    #[test]
    fn local_numbers_need_group_evidence_and_airdate() {
        let numbering = Numbering {
            offset: Some(12),
            total: Some(13),
            season: Some(2),
        };
        let ep = |ep, day: &str| Episode {
            id: ep,
            sort: ep as f64,
            ep: Some(ep as f64),
            name: String::new(),
            name_cn: String::new(),
            airdate: Some(day.into()),
            duration: None,
        };
        let chapters = [ep(1, "2021-01-07"), ep(13, "2021-04-01")];
        let at = |s: &str| s.parse::<chrono::DateTime<Utc>>().unwrap();
        let check = |numbers: &[i64], published| relative_by_group_and_airdate(&chapters, numbering, numbers, 13, 1, at(published));
        // 同组发过 1–12（只能是本季编号），第 13 集播出当周发布 → 本季第 13 集
        assert!(check(&[1, 5, 12, 13], "2021-04-01T16:00:00Z"));
        assert!(check(&[3, 13], "2021-04-07T12:00:00Z"), "播出后一周内的延迟发布");
        // 没有同组证据：发布时间也可能是系列编号字幕组补发第 1 集
        assert!(!check(&[13], "2021-04-01T16:00:00Z"));
        // 同组发过超出本季集数的编号：该组用系列编号
        assert!(!check(&[5, 14, 25], "2021-04-01T16:00:00Z"));
        // 发布时间不在本季第 13 集播出周
        assert!(!check(&[1, 5], "2021-01-07T16:00:00Z"));
        assert!(!check(&[1, 5], "2021-05-20T00:00:00Z"));
        // 偏移未知时不推断
        let unknown = Numbering { offset: None, ..numbering };
        assert!(!relative_by_group_and_airdate(&chapters, unknown, &[1, 5], 13, 1, at("2021-04-01T16:00:00Z")));
    }

    #[test]
    fn episode_dates_only_disambiguate_with_nearby_early_publication() {
        let numbering = Numbering {
            offset: Some(12),
            total: Some(13),
            season: Some(2),
        };
        let ep = |ep, day: &str| Episode {
            id: ep,
            sort: ep as f64,
            ep: Some(ep as f64),
            name: String::new(),
            name_cn: String::new(),
            airdate: Some(day.into()),
            duration: None,
        };
        let chapters = [ep(1, "2021-01-07"), ep(13, "2021-04-01")];
        for (published, expected) in [("2021-01-07T16:00:00Z", Some(1)), ("2021-04-01T16:00:00Z", None)] {
            let date = published.parse().unwrap();
            let f = release_fields("[G] Show [13]", numbering, true, Some((&chapters, date)));
            assert_eq!((!f.episode_pending).then_some(f.episode.unwrap()), expected);
        }
    }

    #[tokio::test]
    async fn picks_exactly_one_best_version_per_episode() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        let at = "2026-11-20T00:00:00+00:00";
        for (g, t) in [
            ("a", "[桜都字幕组] FX战士久留美 / FX Senshi Kurumi-chan [09][1080P][简繁内封]"),
            ("b", "[桜都字幕组] FX战士久留美 / FX Senshi Kurumi-chan [09][1080P][繁体内嵌]"),
            ("c", "[桜都字幕组] FX战士久留美 / FX Senshi Kurumi-chan [09][1080P][简体内嵌]"),
            ("d", "[黒ネズミたち] FX 战士久留美 / FX Senshi Kurumi-chan - 09 (CR 1920x1080 AVC AAC MKV)"),
            ("e", "[ANi] FX Senshi KURUMICHAN /  FX 战士久留美 - 09 [1080P][Baha][WEB-DL][AAC AVC][CHT][MP4]"),
            ("f", "[绿茶字幕组] FX战士久留美 [10][WebRip][1080p][简日内嵌]"),
            ("g", "[绿茶字幕组] FX战士久留美 [10v2][WebRip][1080p][简日内嵌]"),
            ("h", "[绿茶字幕组] FX战士久留美 [10][WebRip][1080p][繁日内嵌]"),
            ("i", "[黒ネズミたち] FX 战士久留美 - 11 (CR 1920x1080 AVC AAC MKV)"),
        ] {
            insert(&db, id, g, t, at).await;
        }
        let sub = svc.get(id).await.expect("get");
        svc.auto_select(&sub, &quick_settings()).await.expect("select");
        // 第 9 集简繁内封；第 10 集同等条件选 v2；第 11 集只有生肉，不下载
        assert_eq!(selected(&db, id).await, vec!["a", "g"]);
        assert_eq!(svc.auto_select(&sub, &quick_settings()).await.expect("again"), 0, "不重复选择");
        // 偏好繁体：重新评估后第 9 集改选繁体版本，同组连贯优先于其他繁体组
        let patch = SubscriptionPatch {
            subtitle: Some("zh-Hant".into()),
            ..Default::default()
        };
        svc.update(id, patch).await.expect("update");
        svc.reevaluate(id, &quick_settings()).await.expect("reevaluate");
        assert_eq!(selected(&db, id).await, vec!["a", "h"], "简繁版本同时满足繁体偏好，保留；第 10 集改为繁体");
    }

    #[tokio::test]
    async fn releases_report_download_state() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        insert(&db, id, "a", "[A] 学生会也有洞！ [01][1080p][简体]", "2026-11-01T00:00:00+00:00").await;
        insert(&db, id, "b", "[B] 学生会也有洞！ [02][1080p][简体]", "2026-11-01T00:00:00+00:00").await;
        insert(&db, id, "c", "[C] 学生会也有洞！ [03][1080p][简体]", "2026-11-01T00:00:00+00:00").await;
        insert(&db, id, "d", "[D] 学生会也有洞！ [04][1080p][简体]", "2026-11-01T00:00:00+00:00").await;
        let rid = |g: &'static str| {
            let db = db.clone();
            async move {
                sqlx::query_as::<_, (i64,)>("SELECT id FROM release WHERE guid = ?")
                    .bind(g)
                    .fetch_one(&db)
                    .await
                    .expect("id")
                    .0
            }
        };
        let task = |release: i64, extra: &'static str| {
            let db = db.clone();
            async move {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "INSERT INTO download_task (release_id, subscription_id, title, torrent_url, tag, save_path{}) VALUES (?, ?, 't', 'x', 'tag-' || ?, '/d'{})",
                    if extra.is_empty() { "" } else { ", state, completed_at, superseded" },
                    extra
                )))
                .bind(release)
                .bind(id)
                .bind(release)
                .execute(&db)
                .await
                .expect("task");
            }
        };
        task(rid("a").await, ", 'seeding', CURRENT_TIMESTAMP, 0").await;
        task(rid("b").await, ", 'downloading', NULL, 0").await;
        task(rid("c").await, ", 'error', NULL, 0").await;
        // 已换源的旧记录不算这个版本的下载
        task(rid("d").await, ", 'error', NULL, 1").await;
        let states: Vec<(Option<i64>, Option<String>)> = svc
            .releases(id)
            .await
            .expect("releases")
            .into_iter()
            .map(|r| (r.episode, r.download_state))
            .collect();
        assert_eq!(
            states,
            [
                (Some(4), None),
                (Some(3), Some("failed".into())),
                (Some(2), Some("downloading".into())),
                (Some(1), Some("downloaded".into()))
            ]
        );
    }

    #[tokio::test]
    async fn manual_choice_locks_and_replaces() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        insert(&db, id, "a", "[A] 学生会也有洞！ [01][1080p][简体]", "2026-11-01T00:00:00+00:00").await;
        insert(&db, id, "b", "[B] 学生会也有洞！ [01][1080p][简体]", "2026-11-02T00:00:00+00:00").await;
        let sub = svc.get(id).await.expect("get");
        svc.auto_select(&sub, &quick_settings()).await.expect("select");
        assert_eq!(selected(&db, id).await, vec!["a"]);
        let (b_id,): (i64,) = sqlx::query_as("SELECT id FROM release WHERE guid = 'b'").fetch_one(&db).await.expect("b");
        // a 下载停滞，原任务 x 正与 a 并行下载；手动指定 b 时 x 不再保留，交给调用方移除
        let (a_id,): (i64,) = sqlx::query_as("SELECT id FROM release WHERE guid = 'a'").fetch_one(&db).await.expect("a");
        sqlx::query("INSERT INTO download_task (id, subscription_id, title, torrent_url, tag, save_path, racing, replaced_by) VALUES (99, ?, 't', 'x', 'aninest-x', '/d', 1, ?)")
            .bind(id)
            .bind(a_id)
            .execute(&db)
            .await
            .expect("racer");
        assert_eq!(svc.choose_release(b_id, None).await.expect("choose"), vec![99]);
        assert_eq!(selected(&db, id).await, vec!["b"]);
        // 重新评估不会动手动选择
        svc.reevaluate(id, &quick_settings()).await.expect("reevaluate");
        assert_eq!(selected(&db, id).await, vec!["b"]);
    }

    #[tokio::test]
    async fn upgrades_recent_unwatched_episodes_only() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        let ago = |d: i64| (Utc::now() - chrono::Duration::days(d)).to_rfc3339();
        insert(&db, id, "a1", "[A] 学生会也有洞！ [01][1080p][中文]", &ago(2)).await;
        insert(&db, id, "a2", "[A] 学生会也有洞！ [02][1080p][中文]", &ago(2)).await;
        insert(&db, id, "a3", "[A] 学生会也有洞！ [03][1080p][中文]", &ago(10)).await;
        let sub = svc.get(id).await.expect("get");
        svc.reparse(&sub).await.expect("parse");
        svc.auto_select(&sub, &quick_settings()).await.expect("select");
        assert_eq!(selected(&db, id).await, vec!["a1", "a2", "a3"]);
        // 第 2 集已看过
        sqlx::query("INSERT INTO media_file (id, anime_id, title, episode, path, size, source) VALUES (1, 1, 't', 2, '/x/2.mkv', 1, 'download')")
            .execute(&db)
            .await
            .expect("m");
        sqlx::query("INSERT INTO playback_history (media_file_id, position) VALUES (1, 600)")
            .execute(&db)
            .await
            .expect("h");
        insert(&db, id, "b1", "[B] 学生会也有洞！ [01][1080p][简体]", &ago(1)).await;
        insert(&db, id, "b2", "[B] 学生会也有洞！ [02][1080p][简体]", &ago(1)).await;
        insert(&db, id, "b3", "[B] 学生会也有洞！ [03][1080p][简体]", &ago(1)).await;
        insert(&db, id, "a1v2", "[A] 学生会也有洞！ [01v2][1080p][中文]", &ago(1)).await;
        svc.reparse(&sub).await.expect("parse");
        let (n, _) = svc.upgrade(&sub, &quick_settings()).await.expect("upgrade");
        assert_eq!(n, 1);
        assert_eq!(selected(&db, id).await, vec!["a2", "a3", "b1"], "只替换一周内未看的第 1 集；同组修正版不洗");
        // 已洗过一次，不再因其他组更好而替换
        insert(&db, id, "d1", "[D] 学生会也有洞！ [01][1080p][简体][v3]", &ago(0)).await;
        svc.reparse(&sub).await.expect("parse");
        assert_eq!(svc.upgrade(&sub, &quick_settings()).await.expect("again").0, 0);
    }

    #[tokio::test]
    async fn replacement_cleanup_follows_version_switches() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        let ago = (Utc::now() - chrono::Duration::days(1)).to_rfc3339();
        insert(&db, id, "a", "[A] 学生会也有洞！ [01][1080p][简体]", &ago).await;
        insert(&db, id, "b", "[B] 学生会也有洞！ [01][1080p][简体]", &ago).await;
        insert(&db, id, "c", "[C] 学生会也有洞！ [01][1080p][简体]", &ago).await;
        let sub = svc.get(id).await.expect("get");
        svc.reparse(&sub).await.expect("parse");
        let rid = |g: &'static str| {
            let db = db.clone();
            async move {
                sqlx::query_as::<_, (i64,)>("SELECT id FROM release WHERE guid = ?")
                    .bind(g)
                    .fetch_one(&db)
                    .await
                    .expect("id")
                    .0
            }
        };
        let (a, b, c) = (rid("a").await, rid("b").await, rid("c").await);
        // A 已下载完成
        svc.choose_release(a, None).await.expect("a");
        sqlx::query("INSERT INTO download_task (release_id, subscription_id, title, torrent_url, tag, save_path, completed_at) VALUES (?, ?, 't', 'x', 'ta', '/d', CURRENT_TIMESTAMP)")
            .bind(a)
            .bind(id)
            .execute(&db)
            .await
            .expect("task");
        let pointer = || {
            let db = db.clone();
            async move {
                sqlx::query_as::<_, (Option<i64>,)>("SELECT replaced_by FROM download_task WHERE tag = 'ta'")
                    .fetch_one(&db)
                    .await
                    .expect("p")
                    .0
            }
        };
        svc.choose_release(b, None).await.expect("b");
        assert_eq!(pointer().await, Some(b));
        // B 未完成就换成 C：A 改为等 C 入库后清理
        svc.choose_release(c, None).await.expect("c");
        assert_eq!(pointer().await, Some(c));
        // 改回 A：撤销 A 的清理
        svc.choose_release(a, None).await.expect("back");
        assert_eq!(pointer().await, None);
    }

    #[tokio::test]
    async fn auto_select_is_idempotent_and_respects_prefs() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        insert(&db, id, "a", "[云光字幕组] 学生会也有洞！ [08][简体双语][1080p]", "2026-12-03T05:56:00+00:00").await;
        insert(&db, id, "b", "【喵萌奶茶屋】[学生会也有洞][08][1080p][繁日双语]", "2026-11-30T14:45:00+00:00").await;
        insert(&db, id, "c", "【喵萌奶茶屋】[学生会也有洞][07][1080p][简日双语]", "2026-11-23T14:45:00+00:00").await;
        insert(&db, id, "d", "[LoliHouse] 学生会也有洞 [01-06][1080p][简繁]", "2026-11-10T00:00:00+00:00").await;

        let sub = svc.get(id).await.expect("get");
        let settings = quick_settings();
        assert_eq!(svc.auto_select(&sub, &settings).await.expect("select"), 2);
        assert_eq!(svc.auto_select(&sub, &settings).await.expect("select again"), 0, "idempotent");

        let view = svc.find_by_anime(1).await.expect("view").expect("exists");
        assert_eq!(view.selected_episodes, vec![7, 8]);
        let rel = svc.releases(id).await.expect("releases");
        let ep8 = rel.iter().find(|r| r.episode == Some(8) && r.status == "selected").expect("ep8");
        assert_eq!(ep8.group_name.as_deref(), Some("云光字幕组"), "繁体版本被排除");
    }

    #[test]
    fn sequel_searches_by_series_name() {
        assert_eq!(
            series_keyword("凡人修仙传 第五季", Some("凡人修仙传 年番")).as_deref(),
            Some("凡人修仙传"),
            "关键字去掉季数优先"
        );
        assert_eq!(
            series_keyword("吞噬星空 宇宙篇", Some("吞噬星空")).as_deref(),
            Some("吞噬星空"),
            "只写篇章名时用系列第一季的番名"
        );
        assert_eq!(series_keyword("吞噬星空 宇宙篇", None), None, "不是续作");
        assert_eq!(series_keyword("吞噬星空", Some("吞噬星空")), None, "与关键字相同不重复搜");
    }

    #[tokio::test]
    async fn downgrade_offer_lists_tiers_that_fill_missing_episodes() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        insert(&db, id, "a", "【喵萌奶茶屋】[学生会也有洞][07][1080p][简日双语]", "2026-11-23T14:45:00+00:00").await;
        insert(&db, id, "b", "[Doomdos] - 学生会也有洞 - 第08话 - [1080p WEB-DL]", "2026-11-30T14:45:00+00:00").await;
        insert(&db, id, "c", "【喵萌奶茶屋】[学生会也有洞][09][1080p][繁日双语]", "2026-12-07T14:45:00+00:00").await;
        let settings = quick_settings();
        let sub = svc.get(id).await.expect("get");
        let offer = svc.downgrade_offer(&sub, &settings, &[7, 8, 9, 10]).await.expect("offer").expect("some");
        assert_eq!(offer.missing, vec![8, 9, 10], "第 7 集按要求有版本，第 10 集没有任何版本");
        assert_eq!(offer.fillable, vec![8, 9]);
        assert_eq!(offer.tiers, vec!["unknown".to_owned(), "zh-Hant".to_owned()]);
        assert_eq!(
            svc.downgrade_offer(&sub, &settings, &[7, 10]).await.expect("offer"),
            None,
            "降级也补不上时不提示"
        );

        svc.accept_downgrade(id, &offer.tiers).await.expect("accept");
        let sub = svc.get(id).await.expect("get");
        assert_eq!(sub.accepted_downgrade, "unknown,zh-Hant");
        assert_eq!(svc.auto_select(&sub, &settings).await.expect("select"), 3);
        assert_eq!(svc.downgrade_offer(&sub, &settings, &[10]).await.expect("offer"), None);

        let bad = SubscriptionPatch {
            accepted_downgrade: Some("480p".into()),
            ..Default::default()
        };
        assert!(svc.update_with_delta(id, bad).await.is_err());
        let clear = SubscriptionPatch {
            accepted_downgrade: Some(String::new()),
            ..Default::default()
        };
        let (view, _) = svc.update_with_delta(id, clear).await.expect("clear");
        assert_eq!(view.subscription.accepted_downgrade, "");

        // 单独指定字幕：之前接受的降级作废，也不再劝降级
        svc.accept_downgrade(id, &["unknown".to_owned()]).await.expect("accept");
        let strict = SubscriptionPatch {
            subtitle: Some("zh-Hans".into()),
            ..Default::default()
        };
        let (view, _) = svc.update_with_delta(id, strict).await.expect("strict");
        assert_eq!(view.subscription.accepted_downgrade, "");
        assert_eq!(svc.downgrade_offer(&view.subscription, &settings, &[10, 11]).await.expect("offer"), None);
    }

    #[tokio::test]
    async fn downgrade_offer_ignores_packs_that_do_not_cover_every_missing_episode() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        sqlx::query("UPDATE anime SET air_date = '2025-01-01' WHERE id = 1")
            .execute(&db)
            .await
            .expect("completed");
        insert(&db, id, "p", "[LoliHouse] 学生会也有洞 [01-06][1080p][简繁]", "2025-04-01T00:00:00+00:00").await;
        insert(&db, id, "t", "【喵萌奶茶屋】[学生会也有洞][03][1080p][繁日双语]", "2025-04-01T00:00:00+00:00").await;
        let settings = quick_settings();
        let sub = svc.get(id).await.expect("get");
        let needed: Vec<i64> = (1..=12).collect();
        let offer = svc
            .downgrade_offer(&sub, &settings, &needed)
            .await
            .expect("offer")
            .expect("部分合集不会被选，第 3 集要降级");
        assert_eq!(offer.fillable, vec![3]);
        assert_eq!(offer.tiers, vec!["zh-Hant".to_owned()]);
        insert(&db, id, "all", "[LoliHouse] 学生会也有洞 [01-12][1080p][简繁]", "2025-04-02T00:00:00+00:00").await;
        assert_eq!(
            svc.downgrade_offer(&sub, &settings, &needed).await.expect("offer"),
            None,
            "覆盖全部缺集的合集会被选中"
        );

        // 从第 3 集开始追：合集含不追的集，自动选集不会选它，第 5 集只有繁体单集，仍要提示
        insert(&db, id, "t5", "【喵萌奶茶屋】[学生会也有洞][05][1080p][繁日双语]", "2025-04-01T00:00:00+00:00").await;
        sqlx::query("UPDATE subscription SET start_episode = 3 WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .expect("start");
        let sub = svc.get(id).await.expect("get");
        let needed: Vec<i64> = (3..=12).collect();
        let offer = svc.downgrade_offer(&sub, &settings, &needed).await.expect("offer").expect("合集含不追的集");
        assert_eq!(offer.fillable, vec![3, 5]);
        assert_eq!(svc.auto_select(&sub, &settings).await.expect("select"), 0, "与自动选集一致：按原要求选不上");
    }

    #[tokio::test]
    async fn episodes_already_in_library_are_not_downloaded() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        insert(&db, id, "a", "[云光字幕组] 学生会也有洞！ [08][简体双语][1080p]", "2026-12-03T05:56:00+00:00").await;
        insert(&db, id, "c", "【喵萌奶茶屋】[学生会也有洞][07][1080p][简日双语]", "2026-11-23T14:45:00+00:00").await;
        // 第 7 集是导入的旧文件；第 8 集的文件已丢失，仍要下载
        sqlx::query("INSERT INTO media_file (anime_id, title, episode, path, size, source) VALUES (1, 't', 7, '/lib/7.mkv', 1, 'scan'), (1, 't', 8, '/lib/8.mkv', 1, 'scan')")
            .execute(&db)
            .await
            .expect("media");
        sqlx::query("UPDATE media_file SET missing = 1 WHERE episode = 8")
            .execute(&db)
            .await
            .expect("missing");
        let sub = svc.get(id).await.expect("get");
        // 在线追番模式不自动选版
        let mut online = quick_settings();
        online.general.watch_mode = crate::config::WatchMode::Online;
        assert_eq!(svc.auto_select(&sub, &online).await.expect("online"), 0);
        assert_eq!(svc.upgrade(&sub, &online).await.expect("online upgrade").0, 0);
        assert!(selected(&db, id).await.is_empty());
        // 下载范围未确认、总集数未知的在线新增番：切回资源库模式也不自动选
        sqlx::query("UPDATE subscription SET range_confirmed = 0 WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .expect("u");
        sqlx::query("UPDATE anime SET eps = NULL").execute(&db).await.expect("eps");
        assert_eq!(svc.auto_select(&sub, &quick_settings()).await.expect("unconfirmed"), 0);
        sqlx::query("UPDATE anime SET eps = 12").execute(&db).await.expect("eps");
        // 已明确为短番：按原默认范围处理
        assert_eq!(svc.auto_select(&sub, &quick_settings()).await.expect("select"), 1);
        assert_eq!(selected(&db, id).await, vec!["a".to_owned()]);
    }

    #[tokio::test]
    async fn completed_show_fills_gaps_with_a_pack_that_overlaps_the_library() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        sqlx::query("UPDATE anime SET air_date = '2025-01-01' WHERE id = 1")
            .execute(&db)
            .await
            .expect("completed");
        insert(&db, id, "d", "[LoliHouse] 学生会也有洞 [01-12][1080p][简繁]", "2025-04-01T00:00:00+00:00").await;
        sqlx::query("INSERT INTO media_file (anime_id, title, episode, path, size, source) VALUES (1, 't', 3, '/lib/3.mkv', 1, 'import')")
            .execute(&db)
            .await
            .expect("media");
        let sub = svc.get(id).await.expect("get");
        assert_eq!(svc.auto_select(&sub, &quick_settings()).await.expect("select"), 1);
        assert_eq!(selected(&db, id).await, vec!["d".to_owned()]);
    }

    #[tokio::test]
    async fn slow_download_switches_once_to_a_qualifying_version() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        insert(&db, id, "a", "[云光字幕组] 学生会也有洞！ [08][简体双语][1080p]", "2026-12-03T05:56:00+00:00").await;
        insert(&db, id, "d", "[LoliHouse] 学生会也有洞 [01-06][1080p][简繁]", "2026-11-10T00:00:00+00:00").await;
        let sub = svc.get(id).await.expect("get");
        let settings = quick_settings();
        svc.auto_select(&sub, &settings).await.expect("select");
        let guid_id = |g: &'static str| {
            let db = db.clone();
            async move {
                let (i,): (i64,) = sqlx::query_as("SELECT id FROM release WHERE guid = ?")
                    .bind(g)
                    .fetch_one(&db)
                    .await
                    .expect("id");
                i
            }
        };
        let a = guid_id("a").await;
        // 同一集没有别的版本：继续下载
        assert_eq!(
            svc.switch_target(&sub, &settings, a, 100, SwitchMode::Stalled).await.expect("keep"),
            Switch::Keep
        );
        // 只有不符合要求（繁体）的版本：不降级，继续下载
        insert(&db, id, "b", "【喵萌奶茶屋】[学生会也有洞][08][1080p][繁日双语]", "2026-11-30T14:45:00+00:00").await;
        let b = guid_id("b").await;
        assert_eq!(
            svc.switch_target(&sub, &settings, a, 100, SwitchMode::Stalled).await.expect("strict"),
            Switch::Keep
        );
        // 有符合要求的版本：换源；种子坏了的换源理由单独标出
        insert(
            &db,
            id,
            "c",
            "[LoliHouse] 学生会也有洞 - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]",
            "2026-12-03T08:00:00+00:00",
        )
        .await;
        let c = guid_id("c").await;
        match svc.switch_target(&sub, &settings, a, 100, SwitchMode::Stalled).await.expect("switch") {
            Switch::To { release, reason } => {
                assert_eq!(release, c);
                assert!(reason.starts_with("换源"), "{reason}");
            }
            other => panic!("{other:?}"),
        }
        match svc.switch_target(&sub, &settings, a, 0, SwitchMode::BadTorrent).await.expect("bad torrent") {
            Switch::To { release, reason } => assert_eq!((release, reason.starts_with("坏种换源")), (c, true), "{reason}"),
            other => panic!("{other:?}"),
        }
        // 每集只换一次：已有换源选上的版本后不再换；坏种不受限制
        sqlx::query("UPDATE release SET select_reason = '换源 · 1080p' WHERE id = ?")
            .bind(a)
            .execute(&db)
            .await
            .expect("reason");
        assert_eq!(
            svc.switch_target(&sub, &settings, a, 100, SwitchMode::Stalled).await.expect("once"),
            Switch::Keep
        );
        assert!(matches!(
            svc.switch_target(&sub, &settings, a, 0, SwitchMode::BadTorrent).await.expect("bad"),
            Switch::To { .. }
        ));
        // 并行中零进度来源的轮换同样不受限制，理由单独标出
        match svc.switch_target(&sub, &settings, a, 100, SwitchMode::DeadSource).await.expect("dead") {
            Switch::To { reason, .. } => assert!(reason.starts_with("零进度换源"), "{reason}"),
            other => panic!("{other:?}"),
        }
        // 替代版本与已有任务是同一个种子：建不起新任务，不能换
        sqlx::query("UPDATE release SET info_hash = 'hc' WHERE id = ?")
            .bind(c)
            .execute(&db)
            .await
            .expect("hash");
        sqlx::query("INSERT INTO download_task (release_id, subscription_id, title, torrent_url, info_hash, tag, save_path) VALUES (?, ?, 't', 'x', 'hc', 'aninest-x', '/d')")
            .bind(a)
            .bind(id)
            .execute(&db)
            .await
            .expect("task");
        assert_eq!(
            svc.switch_target(&sub, &settings, a, 0, SwitchMode::BadTorrent).await.expect("same hash"),
            Switch::Keep
        );
        let _ = b;
        // 合集：已有进度不换，没有进度放弃后重选
        let d = guid_id("d").await;
        assert_eq!(
            svc.switch_target(&sub, &settings, d, 100, SwitchMode::Stalled).await.expect("batch"),
            Switch::Keep
        );
        assert_eq!(
            svc.switch_target(&sub, &settings, d, 0, SwitchMode::Stalled).await.expect("batch"),
            Switch::Reselect
        );
    }

    #[tokio::test]
    async fn migration_reverts_unfinished_relaxed_switches() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        let at = "2025-12-26T00:00:00+00:00";
        // 第 8 集：原版本与换源选上的简体版本都已忽略，当前是降级换源的生肉，还没下完
        insert(&db, id, "a", "[LoliHouse] 学生会也有洞 - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]", at).await;
        insert(&db, id, "b", "[云光字幕组] 学生会也有洞！ [08][简体双语][1080p]", at).await;
        insert(&db, id, "c", "[Raws] 学生会也有洞！ - 08 (CR 1920x1080 AVC AAC MKV)", at).await;
        // 第 9 集：同样情况但已下完，不动；第 10 集：没有可恢复的版本，不动
        insert(&db, id, "d", "[云光字幕组] 学生会也有洞！ [09][简体双语][1080p]", at).await;
        insert(&db, id, "e", "[Raws] 学生会也有洞！ - 09 (CR 1920x1080 AVC AAC MKV)", at).await;
        insert(&db, id, "f", "[Raws] 学生会也有洞！ - 10 (CR 1920x1080 AVC AAC MKV)", at).await;
        // 第 11 集：换源选上过的版本仍留有任务记录（换源前的旧任务），不算可恢复，不动
        insert(&db, id, "g", "[云光字幕组] 学生会也有洞！ [11][简体双语][1080p]", at).await;
        insert(&db, id, "h", "[Raws] 学生会也有洞！ - 11 (CR 1920x1080 AVC AAC MKV)", at).await;
        for (g, status, reason) in [
            ("a", "ignored", "简繁内封 · 1080p"),
            ("b", "ignored", "换源 · 简体内嵌 · 1080p"),
            ("c", "selected", "降级换源 · 未标注字幕 · 1080p"),
            ("d", "ignored", "换源 · 简体内嵌 · 1080p"),
            ("e", "selected", "降级换源 · 未标注字幕 · 1080p"),
            ("f", "selected", "降级换源 · 未标注字幕 · 1080p"),
            ("g", "ignored", "换源 · 简体内嵌 · 1080p"),
            ("h", "selected", "降级换源 · 未标注字幕 · 1080p"),
        ] {
            sqlx::query("UPDATE release SET status = ?, select_reason = ? WHERE guid = ?")
                .bind(status)
                .bind(reason)
                .bind(g)
                .execute(&db)
                .await
                .expect("u");
        }
        sqlx::query("INSERT INTO download_task (release_id, subscription_id, title, torrent_url, tag, save_path, completed_at) SELECT id, ?, 't', 'x', 'aninest-e', '/d', CURRENT_TIMESTAMP FROM release WHERE guid = 'e'")
            .bind(id)
            .execute(&db)
            .await
            .expect("task");
        sqlx::query("INSERT INTO download_task (release_id, subscription_id, title, torrent_url, tag, save_path, superseded) SELECT id, ?, 't', 'x', 'aninest-g', '/d', 1 FROM release WHERE guid = 'g'")
            .bind(id)
            .execute(&db)
            .await
            .expect("superseded task");
        sqlx::raw_sql(include_str!("../../migrations/0021_revert_relaxed_switch.sql"))
            .execute(&db)
            .await
            .expect("migrate");
        let sub = svc.get(id).await.expect("get");
        svc.auto_select(&sub, &quick_settings()).await.expect("select");
        // 第 8 集改回换源选上过的简体版本；原版本仍忽略；第 9、10、11 集不变
        assert_eq!(selected(&db, id).await, vec!["b", "e", "f", "h"]);
    }

    #[tokio::test]
    async fn update_validates_and_resets_locator() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        sqlx::query("UPDATE subscription SET feed_url = 'https://page.example.invalid/RSS/Bangumi?bangumiId=1' WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .expect("set");
        let bad = svc
            .update(
                id,
                SubscriptionPatch {
                    custom_feed_url: Some("file:///etc/passwd".into()),
                    ..Default::default()
                },
            )
            .await;
        assert!(matches!(bad, Err(AppError::Validation { .. })));
        let v = svc
            .update(
                id,
                SubscriptionPatch {
                    keyword: Some("学生会".into()),
                    status: Some("paused".into()),
                    ..Default::default()
                },
            )
            .await
            .expect("update");
        assert_eq!(v.subscription.status, "paused");
        assert!(v.subscription.feed_url.is_none());
    }

    #[tokio::test]
    async fn raises_episode_count_registered_after_subscribing() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        let anime_id: i64 = sqlx::query_scalar("SELECT anime_id FROM subscription WHERE id = ?")
            .bind(id)
            .fetch_one(&db)
            .await
            .expect("anime");
        sqlx::query("UPDATE anime SET eps = 12 WHERE id = ?")
            .bind(anime_id)
            .execute(&db)
            .await
            .expect("eps");
        let stored = || async {
            sqlx::query_scalar::<_, Option<i64>>("SELECT eps FROM anime WHERE id = ?")
                .bind(anime_id)
                .fetch_one(&db)
                .await
                .expect("eps")
        };

        // 追番后 Bangumi 补登到 24 集：总集数跟着变大
        assert_eq!(svc.raise_eps(anime_id, Some(12), 24).await.expect("raise"), Some(24));
        assert_eq!(stored().await, Some(24));
        // 章节列表暂时变少（接口不完整等）：不改小
        assert_eq!(svc.raise_eps(anime_id, Some(24), 10).await.expect("keep"), Some(24));
        assert_eq!(stored().await, Some(24));
        // 原来不知道集数
        sqlx::query("UPDATE anime SET eps = 0 WHERE id = ?")
            .bind(anime_id)
            .execute(&db)
            .await
            .expect("eps");
        assert_eq!(svc.raise_eps(anime_id, Some(0), 52).await.expect("unknown"), Some(52));
        assert_eq!(stored().await, Some(52));
        assert_eq!(svc.raise_eps(anime_id, None, 0).await.expect("empty"), None);
    }

    #[test]
    fn film_releases_matched_only_by_the_tv_name_are_not_auto_downloaded() {
        // 剧场版「剧场版 白箱」：去掉字样的别名「白箱」就是 TV 的番名
        let strict = ["剧场版 白箱", "劇場版 SHIROBAKO"];
        let names = ["剧场版 白箱", "劇場版 SHIROBAKO", "白箱", "SHIROBAKO"];
        let check = |title: &str| only_by_stripped_alias(release_title_match(title, &names), title, &strict, true);
        assert_eq!(check("[VCB-Studio] 白箱 / SHIROBAKO [Ma10p_1080p]"), TitleMatch::Likely, "TV 整季包");
        assert_eq!(check("[G] 剧场版 白箱 [1080p][简体]"), TitleMatch::Exact);
        assert_eq!(check("[G] 劇場版 SHIROBAKO [1080p]"), TitleMatch::Exact);
        // 去掉字样后是剧场版自己的片名（不等于 TV 番名）：归入严格名单，不带字样的资源照常自动下载
        let strict = ["剧场版 刀剑神域 进击篇", "刀剑神域 进击篇"];
        let title = "[G] 刀剑神域 进击篇 [1080p][简体]";
        assert_eq!(
            only_by_stripped_alias(release_title_match(title, &strict), title, &strict, false),
            TitleMatch::Exact
        );
        // 番名本身不带「剧场版」（柯南、哥斯拉）：没有去字样的别名，不降级
        let names = ["哥斯拉 怪兽行星", "剧场版 哥斯拉 怪兽行星"];
        let title = "[EX8][哥斯拉：怪兽行星][2017][1080p][WEB][简体][x264]";
        assert_eq!(
            only_by_stripped_alias(release_title_match(title, &names), title, &names, false),
            TitleMatch::Exact
        );
    }

    #[tokio::test]
    async fn unsubscribe_cascades_releases() {
        let (_tmp, db, id) = setup().await;
        insert(&db, id, "a", "[A] X [01][1080p][简体]", "2026-10-01T00:00:00+00:00").await;
        SubscriptionService::new(&db).unsubscribe(id).await.expect("unsub");
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM release").fetch_one(&db).await.expect("count");
        assert_eq!(n, 0);
    }

    /// 真实网络：全部来源刷新一部番，看各站入库、可信、去重与季度判断。
    /// `LIVE_SITES=<站点链接,...> LIVE_BGM=<条目 ID> cargo test --lib -- --ignored live_all_sources --nocapture`
    #[tokio::test]
    #[ignore]
    async fn live_all_sources() {
        use crate::providers::http::Http;
        use std::sync::Arc;
        let id: i64 = std::env::var("LIVE_BGM").ok().and_then(|v| v.parse().ok()).unwrap_or(400602);
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        let svc = SubscriptionService::new(&db);
        let http = Arc::new(Http::new(&crate::config::NetworkSettings::default(), db.clone()).expect("http"));
        let bangumi = Bangumi::new(http.clone());
        let detail = bangumi.detail(id).await.expect("detail");
        svc.upsert_anime(&detail.base).await.expect("anime");
        let keyword = if detail.base.name_cn.is_empty() {
            detail.base.name.clone()
        } else {
            detail.base.name_cn.clone()
        };
        sqlx::query("INSERT INTO subscription (anime_id, keyword, status) VALUES (?, ?, 'paused')")
            .bind(id)
            .bind(&keyword)
            .execute(&db)
            .await
            .expect("sub");
        // 资源站由环境变量给出（逗号分隔的站点链接），仓库里不写站点地址
        let search = SiteSearch::new(http.clone());
        let mut settings = Settings::default();
        for link in std::env::var("LIVE_SITES").expect("LIVE_SITES").split(',') {
            settings.subscription.sites.push(search.detect(link).await.expect("detect").site);
        }
        let page_sites: Vec<String> = settings
            .subscription
            .sites
            .iter()
            .filter(|s| s.kind == SiteKind::BangumiPage)
            .map(|s| s.id.clone())
            .collect();
        let out = svc
            .refresh(
                &CustomRss::new(http.clone()),
                &search,
                &bangumi,
                &settings,
                1,
                (&crate::core::policy::Gate::default(), 0),
            )
            .await
            .expect("refresh");
        let sub = svc.get(1).await.expect("sub");
        println!(
            "{} eps={:?} air={:?} offset={:?} new={} notice={:?}",
            keyword, detail.base.eps, detail.base.air_date, sub.auto_offset, out.new_releases, sub.last_notice
        );
        type Row = (Option<String>, bool, Option<i64>, Option<i64>, String);
        let rows: Vec<Row> = sqlx::query_as("SELECT site, trusted, episode, ep_to, CASE WHEN episode_pending = 1 THEN '[待确认] ' ELSE '' END || title FROM release ORDER BY trusted DESC, episode DESC")
            .fetch_all(&db)
            .await
            .expect("rows");
        for r in &rows {
            println!("{:?} {} ep={:?}-{:?} {}", r.0, r.1, r.2, r.3, r.4.chars().take(90).collect::<String>());
        }
        let eps = detail.base.eps.unwrap_or(0);
        let beyond: Vec<_> = rows
            .iter()
            .filter(|r| r.1 && eps > 0 && !r.0.as_ref().is_some_and(|s| page_sites.contains(s)) && r.2.is_some_and(|e| e > eps))
            .collect();
        assert!(beyond.is_empty(), "可信资源的集数超出本季：{beyond:?}");
    }

    async fn release_id(db: &SqlitePool, guid: &str) -> i64 {
        sqlx::query_scalar("SELECT id FROM release WHERE guid = ?")
            .bind(guid)
            .fetch_one(db)
            .await
            .expect("id")
    }

    #[tokio::test]
    async fn draft_is_hidden_until_confirmed_and_pins_version() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        sqlx::query("UPDATE subscription SET draft = 1").execute(&db).await.expect("draft");
        insert(&db, id, "a1", "[云光字幕组] 学生会也有洞！ [01][简体双语][1080p]", "2026-12-01T00:00:00+00:00").await;
        insert(&db, id, "a2", "[云光字幕组] 学生会也有洞！ [01][简体双语][720p]", "2026-12-01T00:00:00+00:00").await;
        insert(&db, id, "b1", "[LoliHouse] 学生会也有洞 [01][1080p][简繁内封]", "2026-12-01T00:00:00+00:00").await;
        let settings = quick_settings();
        // 草稿：不选种、不出现在列表与已追判定里
        assert_eq!(svc.auto_select(&svc.get(id).await.unwrap(), &settings).await.unwrap(), 0);
        assert!(svc.list().await.unwrap().is_empty());
        assert!(svc.find_by_anime(1).await.unwrap().is_none());
        assert!(svc.poll_infos().await.unwrap().is_empty());
        // 字幕组与版本可供挑选
        let groups = svc.groups(id).await.unwrap();
        let yun = groups.iter().find(|g| g.name == "云光字幕组").expect("group");
        assert_eq!(yun.versions.len(), 2);
        let v720 = yun.versions.iter().find(|v| v.resolution.as_deref() == Some("720p")).expect("720p");
        assert_eq!(v720.episodes, vec![1]);
        // 已有草稿时再次准备追番复用同一条
        let bangumi = Bangumi::new(std::sync::Arc::new(crate::providers::http::Http::new(&Default::default(), db.clone()).unwrap()));
        assert_eq!(svc.subscribe_draft(&bangumi, 1).await.unwrap(), (id, true));
        // 确认：只下选定的版本（720p），即使 1080p 是偏好
        let pin = rules::VersionPin::parse(&v720.key).expect("pin");
        svc.confirm_draft(id, Some("云光字幕组"), Some(&pin), None, true).await.unwrap();
        assert_eq!(svc.reevaluate(id, &settings).await.unwrap(), 1);
        assert_eq!(selected(&db, id).await, vec!["a2"]);
        assert!(svc.find_by_anime(1).await.unwrap().is_some());
        let sub = svc.get(id).await.unwrap();
        assert_eq!(sub.pinned_version.as_deref(), Some(v720.key.as_str()));
        // 下载不动也不跨组、不跨版本换种
        let a2 = release_id(&db, "a2").await;
        assert_eq!(svc.switch_target(&sub, &settings, a2, 100, SwitchMode::Stalled).await.unwrap(), Switch::Keep);
        // 手动改清晰度：指定的版本失效
        let patch = SubscriptionPatch {
            resolution: Some("1080p".into()),
            ..Default::default()
        };
        assert!(svc.update(id, patch).await.unwrap().subscription.pinned_version.is_none());
    }

    #[tokio::test]
    async fn drafts_are_discarded_and_expire() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        // 正式订阅不受放弃与清理影响
        svc.discard_draft(id).await.unwrap();
        sqlx::query("UPDATE subscription SET created_at = datetime('now', '-2 hours')")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(svc.cleanup_drafts().await.unwrap(), 0);
        sqlx::query("UPDATE subscription SET draft = 1").execute(&db).await.unwrap();
        assert_eq!(svc.cleanup_drafts().await.unwrap(), 1);
        assert!(svc.get(id).await.is_err());
        let (draft, _) = svc.insert_draft(1, "学生会也有洞！").await.unwrap();
        assert_eq!(svc.cleanup_drafts().await.unwrap(), 0, "刚建的草稿保留");
        svc.discard_draft(draft).await.unwrap();
        assert!(svc.get(draft).await.is_err());
    }

    #[tokio::test]
    async fn switching_group_keeps_finished_episodes() {
        let (_tmp, db, id) = setup().await;
        let svc = SubscriptionService::new(&db);
        for (guid, title) in [
            ("a1", "[云光字幕组] 学生会也有洞！ [01][简体双语][1080p]"),
            ("a2", "[云光字幕组] 学生会也有洞！ [02][简体双语][1080p]"),
            ("b1", "[LoliHouse] 学生会也有洞 [01][1080p][简繁内封]"),
            ("b2", "[LoliHouse] 学生会也有洞 [02][1080p][简繁内封]"),
        ] {
            insert(&db, id, guid, title, "2026-12-01T00:00:00+00:00").await;
        }
        let settings = quick_settings();
        sqlx::query("UPDATE subscription SET group_name = '云光字幕组'").execute(&db).await.unwrap();
        svc.auto_select(&svc.get(id).await.unwrap(), &settings).await.unwrap();
        assert_eq!(selected(&db, id).await, vec!["a1", "a2"]);
        let a1 = release_id(&db, "a1").await;
        let a2 = release_id(&db, "a2").await;
        sqlx::query("INSERT INTO download_task (release_id, subscription_id, title, torrent_url, tag, save_path, completed_at) VALUES (?, ?, 't', 'x', 'ta', '/d', CURRENT_TIMESTAMP)")
            .bind(a1)
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO download_task (release_id, subscription_id, title, torrent_url, tag, save_path, attempts) VALUES (?, ?, 't', 'x', 'tb', '/d', 1)",
        )
        .bind(a2)
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
        let unfinished = svc.unfinished_tasks(id).await.unwrap();
        assert_eq!(unfinished.len(), 1, "只有第 2 集未完成");
        // 调用方先移除未完成的任务
        sqlx::query("DELETE FROM download_task WHERE id = ?")
            .bind(unfinished[0].0)
            .execute(&db)
            .await
            .unwrap();
        let pin = rules::VersionPin {
            resolution: Some("1080p".into()),
            subtitle: Some("zh-Hans+Hant".into()),
            sub_format: Some("internal".into()),
        };
        let released: Vec<i64> = unfinished.iter().filter_map(|t| t.2).collect();
        assert_eq!(svc.switch_group(id, Some("LoliHouse"), Some(&pin), &released, &settings).await.unwrap(), 1);
        assert_eq!(selected(&db, id).await, vec!["a1", "b2"], "已完成的第 1 集保留，第 2 集换成新字幕组");
        let locked: bool = sqlx::query_scalar("SELECT locked FROM release WHERE id = ?")
            .bind(a1)
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(locked, "保留的集不被洗版换掉");
        // 换回原字幕组：第 2 集原来那个版本仍能选到
        let pin = rules::VersionPin {
            resolution: Some("1080p".into()),
            subtitle: Some("zh-Hans".into()),
            sub_format: None,
        };
        let a2_status: String = sqlx::query_scalar("SELECT status FROM release WHERE id = ?")
            .bind(a2)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(a2_status, "available", "移除任务后资源恢复为候选");
        let b2 = release_id(&db, "b2").await;
        sqlx::query("DELETE FROM download_task WHERE release_id = ?")
            .bind(b2)
            .execute(&db)
            .await
            .unwrap();
        svc.switch_group(id, Some("云光字幕组"), Some(&pin), &[], &settings).await.unwrap();
        assert_eq!(selected(&db, id).await, vec!["a1", "a2"]);
    }

    #[tokio::test]
    async fn split_cour_drops_previous_part_and_maps_continued_numbering() {
        let (_tmp, db, id) = setup().await;
        // 第 2 部分：共 11 集，接续第 1 部分的 13 集编号
        sqlx::query("UPDATE anime SET eps = 11").execute(&db).await.unwrap();
        sqlx::query("UPDATE subscription SET auto_offset = 13, offset_source = 'direct'")
            .execute(&db)
            .await
            .unwrap();
        insert(
            &db,
            id,
            "prev",
            "[黒ネズミたち] 学生会也有洞！ Part 2 - 13 (ABEMA 1920x1080 AVC AAC MKV)",
            "2026-10-10T00:00:00+00:00",
        )
        .await;
        insert(
            &db,
            id,
            "ep1",
            "[黒ネズミたち] 学生会也有洞！ Part 2 - 14 (ABEMA 1920x1080 AVC AAC MKV)",
            "2026-10-16T00:00:00+00:00",
        )
        .await;
        insert(
            &db,
            id,
            "nix",
            "[Nix-Raws] 学生会也有洞！ S01E21 [CR WEB-DL 1080p AVC AAC][简繁内封]",
            "2026-12-01T00:00:00+00:00",
        )
        .await;
        let rows: Vec<(String, Option<i64>, bool)> = sqlx::query_as("SELECT guid, episode, episode_pending FROM release ORDER BY guid")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(
            rows,
            vec![("ep1".into(), Some(1), false), ("nix".into(), Some(8), false)],
            "第 1 部分的资源清除，S01E21 换算为第 8 集"
        );
    }
}
