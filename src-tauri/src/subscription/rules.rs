//! 下载规则：从候选资源中为每一集挑选唯一的最佳版本。纯函数，便于测试。
//!
//! 硬条件：字幕语言与清晰度在首选或用户开启的降级档位内、字幕组与关键字过滤、单集/合集规则。
//! 比较：字幕语言（首选 > 降级档位，按顺序）> 清晰度（同上，体积异常小扣分）；
//! 测速开启时先排除无响应、优先持续下载的版本，再按属性与均速加权。
//! 同分时同组连贯 > 修正版 > 体积小 > 先发布。口碑、字幕形式、来源只写进理由；修正版只用于同分比较，不计分。
//! 降级是立即的：没有首选版本就选得分最高的降级档位；之后出现首选版本时由洗版换回。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{DateTime, Duration, Utc};

use super::groups;
use crate::config::{Resolution, SubtitleLanguage};

/// 降级档位的扣分：远大于其他各项加分之和，档位严格优先（字幕档位 > 清晰度档位 > 其他），
/// 首选档位的任何版本都胜过降级档位；也远大于洗版门槛 [`WASH_MARGIN`]，首选版本出现后能洗回
const SUBTITLE_TIER_STEP: i64 = 10_000;
const RESOLUTION_TIER_STEP: i64 = 1_000;

#[derive(Debug, Clone)]
pub struct Prefs {
    pub resolution: Resolution,
    pub subtitle: SubtitleLanguage,
    /// 用户指定的字幕组（精确匹配，忽略大小写）
    pub group: Option<String>,
    /// 用户指定的版本（清晰度、字幕语言、字幕形式精确一致）
    pub version: Option<VersionPin>,
    /// 包含词：默认需全部满足，[`Self::include_any`] 为真时满足任一即可
    pub include: Vec<WordRule>,
    pub include_any: bool,
    /// 排除词：单部番的与全局的合在一起，命中任一即排除
    pub exclude: Vec<WordRule>,
    /// 没有首选清晰度时依次接受的清晰度（`720p`、`2160p` 等），按顺序
    pub resolution_fallback: Vec<&'static str>,
    /// 没有首选字幕语言时依次接受的字幕：另一种中文（`zh-Hant` / `zh-Hans`）、未标注字幕（`unknown`），按顺序
    pub subtitle_fallback: Vec<&'static str>,
    /// 新集首次出现后等待更好版本的时间
    pub wait: Duration,
    /// 已完结：允许选择覆盖全部缺集的合集
    pub completed: bool,
    pub total_eps: Option<u32>,
}

/// 指定的版本：各项为 `None` 表示资源未标注该项，也须一致
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VersionPin {
    pub resolution: Option<String>,
    pub subtitle: Option<String>,
    pub sub_format: Option<String>,
}

impl VersionPin {
    /// 存储形式：「1080p|zh-Hans+Hant|internal」，未标注的项留空
    pub fn key(&self) -> String {
        [&self.resolution, &self.subtitle, &self.sub_format]
            .map(|v| v.as_deref().unwrap_or(""))
            .join("|")
    }

    pub fn parse(s: &str) -> Option<Self> {
        let mut it = s.split('|').map(|v| (!v.trim().is_empty()).then(|| v.trim().to_owned()));
        let pin = Self {
            resolution: it.next()?,
            subtitle: it.next()?,
            sub_format: it.next()?,
        };
        it.next().is_none().then_some(pin)
    }

    fn matches(&self, c: &Candidate) -> bool {
        self.resolution == c.resolution && self.subtitle == c.subtitle && self.sub_format == c.sub_format
    }
}

#[derive(Debug, Clone, Default)]
pub struct Candidate {
    pub id: i64,
    pub title: String,
    pub group: Option<String>,
    /// 单集的集数；合集为起始集
    pub episode: Option<u32>,
    /// 合集的结束集
    pub ep_to: Option<u32>,
    pub resolution: Option<String>,
    pub subtitle: Option<String>,
    pub is_batch: bool,
    pub sub_format: Option<String>,
    pub source: Option<String>,
    pub version: u32,
    pub size: Option<i64>,
    /// RFC3339
    pub published_at: Option<String>,
}

/// 已选定的集数范围（单集 from == to）
#[derive(Debug, Clone)]
pub struct Chosen {
    pub from: u32,
    pub to: u32,
    pub group: Option<String>,
    /// 用户手动选择并锁定
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub id: i64,
    /// 展示给用户的选择理由，如「同组连贯 · 简繁内封 · 1080p」
    pub reason: String,
}

/// 一个过滤词：普通词按忽略大小写的子串匹配；写成 `/…/` 时按正则匹配（忽略大小写）。
#[derive(Debug, Clone)]
pub enum WordRule {
    Plain(String),
    Regex(regex::Regex),
}

impl WordRule {
    /// `lower` 为已转小写的标题
    pub fn matches(&self, lower: &str) -> bool {
        match self {
            Self::Plain(w) => lower.contains(w.as_str()),
            Self::Regex(re) => re.is_match(lower),
        }
    }
}

const WORD_SEPARATORS: [char; 4] = [',', '，', ' ', '\n'];

/// 把「a, b c /正则/」形式的过滤词拆开：逗号、空格、换行分隔；`/` 开头的词一直取到后面紧跟分隔符或结尾的 `/`，
/// 正则里因此可以有空格和逗号。返回 (原文, 是否正则)
fn tokens(s: &str) -> Vec<(&str, bool)> {
    let mut out = Vec::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start_matches(WORD_SEPARATORS);
        if rest.is_empty() {
            return out;
        }
        if let Some(body) = rest.strip_prefix('/') {
            let close = body
                .char_indices()
                .find(|(i, c)| *c == '/' && body[i + 1..].chars().next().is_none_or(|n| WORD_SEPARATORS.contains(&n)) && *i > 0);
            if let Some((i, _)) = close {
                out.push((&body[..i], true));
                rest = &body[i + 1..];
                continue;
            }
        }
        let end = rest.find(WORD_SEPARATORS).unwrap_or(rest.len());
        out.push((&rest[..end], false));
        rest = &rest[end..];
    }
}

fn build_regex(pattern: &str) -> Result<regex::Regex, regex::Error> {
    regex::RegexBuilder::new(pattern).case_insensitive(true).size_limit(1 << 20).build()
}

/// 解析过滤词，正则写错时返回出错的那一个词与原因（保存设置时校验用）
pub fn parse_words(s: &str) -> Result<Vec<WordRule>, String> {
    tokens(s)
        .into_iter()
        .map(|(w, re)| match re {
            true => build_regex(w).map(WordRule::Regex).map_err(|e| format!("/{w}/：{e}")),
            false => Ok(WordRule::Plain(w.to_lowercase())),
        })
        .collect()
}

/// 解析过滤词；写错的正则跳过（保存时已校验，这里只防旧数据）
pub fn words(s: &str) -> Vec<WordRule> {
    tokens(s)
        .into_iter()
        .filter_map(|(w, re)| match re {
            true => build_regex(w).ok().map(WordRule::Regex),
            false => Some(WordRule::Plain(w.to_lowercase())),
        })
        .collect()
}

fn resolution_str(r: Resolution) -> Option<&'static str> {
    match r {
        Resolution::P2160 => Some("2160p"),
        Resolution::P1080 => Some("1080p"),
        Resolution::P720 => Some("720p"),
        Resolution::Any => None,
    }
}

fn parse_time(s: &Option<String>) -> Option<DateTime<Utc>> {
    s.as_deref().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc))
}

/// 候选的字幕需要哪个降级档位才能选用：`None` 为首选（或偏好不限）
fn subtitle_downgrade(p: &Prefs, c: &Candidate) -> Option<&'static str> {
    match (p.subtitle, c.subtitle.as_deref()) {
        (_, None) => Some("unknown"),
        (SubtitleLanguage::ZhHans, Some("zh-Hant")) => Some("zh-Hant"),
        (SubtitleLanguage::ZhHant, Some("zh-Hans")) => Some("zh-Hans"),
        _ => None,
    }
}

/// 候选的字幕落在哪个降级档位：`None` 为首选（或偏好不限），`Some(i)` 为第 i 个降级档位。
/// 返回 `Err(())` 表示不在任何开启的档位内。未标注字幕（生肉、日语等）只能作为降级档位。
fn subtitle_tier(p: &Prefs, c: &Candidate) -> Result<Option<usize>, ()> {
    let Some(tier) = subtitle_downgrade(p, c) else { return Ok(None) };
    p.subtitle_fallback.iter().position(|t| *t == tier).map(Some).ok_or(())
}

/// 订阅可以额外接受的降级档位：字幕（`unknown` 未标注、`zh-Hant`、`zh-Hans`）与清晰度（`2160p`、`1080p`、`720p`）
pub fn downgrade_tier(s: &str) -> Option<&'static str> {
    ["unknown", "zh-Hant", "zh-Hans", "2160p", "1080p", "720p"].into_iter().find(|t| *t == s)
}

impl Prefs {
    /// 在降级顺序末尾追加额外接受的档位（已有的不重复）
    pub fn with_downgrade(mut self, tiers: &[&'static str]) -> Self {
        for &tier in tiers {
            let list = if tier.ends_with('p') {
                &mut self.resolution_fallback
            } else {
                &mut self.subtitle_fallback
            };
            if !list.contains(&tier) {
                list.push(tier);
            }
        }
        self
    }
}

/// 候选按当前要求能否选用（不含等待窗口与合集规则）
pub fn acceptable(p: &Prefs, c: &Candidate) -> bool {
    passes_filters(p, c) && subtitle_ok(p, c)
}

/// 候选按当前要求不能选用、但接受哪些降级档位后就能选用；字幕组、关键字等其他条件不满足或本来就能选用时为 None
pub fn missing_tiers(p: &Prefs, c: &Candidate) -> Option<Vec<&'static str>> {
    if p.version.is_some() || acceptable(p, c) {
        return None;
    }
    let mut need = Vec::new();
    if subtitle_tier(p, c).is_err() {
        need.push(subtitle_downgrade(p, c)?);
    }
    if resolution_tier(p, c).is_err() {
        need.push(downgrade_tier(c.resolution.as_deref()?)?);
    }
    let relaxed = p.clone().with_downgrade(&need);
    (!need.is_empty() && acceptable(&relaxed, c)).then_some(need)
}

/// 档位次序：0 为首选，i + 1 为第 i 个降级档位；不在开启档位内的排在所有档位之后，
/// 没有配置该项降级顺序时不分档
fn tiers(p: &Prefs, c: &Candidate) -> (usize, usize) {
    if p.version.is_some() {
        return (0, 0);
    }
    let rank = |t: Result<Option<usize>, ()>, n: usize| match t {
        Ok(None) => 0,
        Ok(Some(i)) => i + 1,
        Err(()) if n == 0 => 0,
        Err(()) => n + 1,
    };
    (
        rank(subtitle_tier(p, c), p.subtitle_fallback.len()),
        rank(resolution_tier(p, c), p.resolution_fallback.len()),
    )
}

/// 是否为降级选用的版本：洗回更靠前的档位不受「每集洗版一次」限制
pub fn degraded(p: &Prefs, c: &Candidate) -> bool {
    tiers(p, c) != (0, 0)
}

pub(super) fn subtitle_ok(p: &Prefs, c: &Candidate) -> bool {
    // 指定了版本：字幕由版本精确限定（含未标注），不按偏好分档
    p.version.is_some() || subtitle_tier(p, c).is_ok()
}

/// 候选的清晰度落在哪个降级档位，含义同 [`subtitle_tier`]。清晰度未知的资源不受限制（得分较低）。
fn resolution_tier(p: &Prefs, c: &Candidate) -> Result<Option<usize>, ()> {
    match (resolution_str(p.resolution), c.resolution.as_deref()) {
        (Some(want), Some(got)) if want != got => p.resolution_fallback.iter().position(|r| *r == got).map(Some).ok_or(()),
        _ => Ok(None),
    }
}

/// 字幕语言档位：明确简/繁 2，未区分简繁的中文 1，未标注 0
fn subtitle_rank(c: &Candidate) -> i64 {
    match c.subtitle.as_deref() {
        Some("zh") => 1,
        Some(_) => 2,
        None => 0,
    }
}

/// 硬性条件（不含字幕语言与单集/合集规则，由调用方组合）：字幕组、关键字与清晰度档位。
pub(super) fn passes_filters(p: &Prefs, c: &Candidate) -> bool {
    let title = c.title.to_lowercase();
    if p.exclude.iter().any(|w| w.matches(&title)) {
        return false;
    }
    let hit = |w: &WordRule| w.matches(&title);
    let included = match p.include_any {
        true => p.include.is_empty() || p.include.iter().any(hit),
        false => p.include.iter().all(hit),
    };
    if !included {
        return false;
    }
    if resolution_tier(p, c).is_err() {
        return false;
    }
    if let Some(group) = p.group.as_deref().map(str::trim).filter(|g| !g.is_empty())
        && !c.group.as_deref().is_some_and(|g| g.trim().eq_ignore_ascii_case(group))
    {
        return false;
    }
    p.version.as_ref().is_none_or(|v| v.matches(c))
}

/// 候选的得分：只计用户关心的目标（字幕语言、清晰度，异常小的文件扣分；修正版不加分）。
/// 字幕组口碑、字幕形式、来源等细项只写进选择理由，不参与比较：
/// 自动挑选与洗版都只比 `core`，同分时先保持同组连贯，再挑体积小的。
#[derive(Debug, Clone, Copy)]
struct Score {
    core: i64,
    same_group: bool,
}

/// 自动挑选的次序（返回 Greater 表示 a 更优）：目标得分 → 同组连贯 → 体积小 → 先发布
fn pick_order(a: (&Candidate, Score), b: (&Candidate, Score)) -> std::cmp::Ordering {
    let size = |c: &Candidate| c.size.filter(|n| *n > 0).unwrap_or(i64::MAX);
    a.1.core
        .cmp(&b.1.core)
        .then(a.1.same_group.cmp(&b.1.same_group))
        // 同等条件下修正版优先；修正版不计入得分，不会因此触发洗版
        .then(a.0.version.cmp(&b.0.version))
        .then_with(|| size(b.0).cmp(&size(a.0)))
        .then_with(|| later_first(a.0, b.0))
}

fn score(p: &Prefs, c: &Candidate, continuity: Option<&str>) -> (Score, Vec<String>) {
    let mut s = 0;
    let mut why = Vec::new();

    // 字幕语言
    let sub_label = match c.subtitle.as_deref() {
        Some("zh-Hans") => Some("简体"),
        Some("zh-Hant") => Some("繁体"),
        Some("zh-Hans+Hant") => Some("简繁"),
        Some("zh") => Some("中文"),
        _ => None,
    };
    // 字幕语言优先于其他所有项（ADR 0005）：两档之间的差距大于修正版、清晰度等加分之和
    s += 100 * subtitle_rank(c);
    // 降级档位排在首选档位的所有版本之后，按用户顺序依次递减
    let (sub_tier, res_tier) = tiers(p, c);
    s -= SUBTITLE_TIER_STEP * sub_tier as i64 + RESOLUTION_TIER_STEP * res_tier as i64;
    if sub_tier + res_tier > 0 {
        why.push("降级".to_owned());
    }

    // 清晰度
    match (resolution_str(p.resolution), c.resolution.as_deref()) {
        (Some(want), Some(got)) if want == got => s += 30,
        (None, Some("2160p")) => s += 32,
        (None, Some("1080p")) => s += 30,
        (None, Some(_)) => s += 20,
        _ => {}
    }

    // 字幕组：同组连贯参与比较，口碑只写进理由
    let tier = c.group.as_deref().map(groups::tier).unwrap_or_default();
    let same_group = continuity.is_some_and(|g| c.group.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(g)));
    if same_group {
        why.push("同组连贯".to_owned());
    } else if tier == groups::Tier::A {
        why.push("口碑字幕组".to_owned());
    }

    // 字幕形式
    let format_label = match c.sub_format.as_deref() {
        Some("internal") => Some("内封"),
        Some("embedded") => Some("内嵌"),
        Some("external") => Some("外挂"),
        _ => None,
    };
    match (sub_label, format_label) {
        (Some(l), Some(f)) => why.push(format!("{l}{f}")),
        (Some(l), None) => why.push(l.to_owned()),
        (None, _) => why.push("未标注字幕".to_owned()),
    }

    if c.source.as_deref() == Some("bdrip") {
        why.push("BD".to_owned());
    }
    // 修正版不加分：同等条件下挑选时优先（见 pick_order），但不会因此触发洗版或换源
    if c.version >= 2 {
        why.push(format!("v{}", c.version));
    }
    if let Some(r) = &c.resolution {
        why.push(r.clone());
    }

    // 体积异常小（疑似错误文件或低码率转制）
    if !c.is_batch && c.size.is_some_and(|b| b > 0 && b < 80 << 20) && c.resolution.as_deref().is_some_and(|r| r != "720p") {
        s -= 25;
    }
    (Score { core: s, same_group }, why)
}

/// A zero sample means no verified data in the test window. Never confuse
/// that with a disabled probe (an empty map) or a test still in flight (None).
#[derive(Clone, Copy, Debug, Default)]
pub struct Speed {
    pub rate: i64,
    pub quiet: bool,
}

pub type Speeds = HashMap<i64, Speed>;

impl Speed {
    fn label(self) -> String {
        let suffix = if self.quiet { "，近期无新增" } else { "" };
        if self.rate >= 1 << 20 {
            format!("实测均速 {:.1} MB/s{suffix}", self.rate as f64 / 1048576.)
        } else {
            format!("实测均速 {:.1} KB/s{suffix}", self.rate as f64 / 1024.)
        }
    }
}

fn best<'a>(p: &Prefs, candidates: &[&'a Candidate], continuity: Option<&str>, speeds: &Speeds, switching: bool) -> Option<(&'a Candidate, Vec<String>)> {
    // When several versions can transfer, give a useful sustained download
    // priority over a trickle. On slow connections the floor scales down.
    let fastest = speeds.values().filter(|s| !s.quiet).map(|s| s.rate).max().unwrap_or(0);
    let floor = (fastest / 4).min(256 * 1024);
    candidates
        .iter()
        .copied()
        .filter_map(|c| {
            let (mut points, mut why) = score(p, c, continuity);
            let mut availability = 0;
            let mut rate = 0;
            if !speeds.is_empty() {
                let speed = *speeds.get(&c.id)?;
                if speed.rate <= 0 || switching && speed.quiet {
                    return None;
                }
                availability = if speed.quiet {
                    0
                } else if speed.rate < floor {
                    1
                } else {
                    2
                };
                // A doubling adds 12 points. The cap keeps a fast transfer from
                // overriding language preferences or an explicit fallback order.
                points.core += (12. * (speed.rate as f64 / 32768.).log2().clamp(0., 6.)).round() as i64;
                rate = speed.rate;
                why.push(speed.label());
            }
            Some((c, points, why, availability, rate))
        })
        .max_by(|a, b| {
            a.3.cmp(&b.3)
                .then_with(|| if switching { a.4.cmp(&b.4) } else { std::cmp::Ordering::Equal })
                .then_with(|| pick_order((a.0, a.1), (b.0, b.1)))
        })
        .map(|(c, _, why, ..)| (c, why))
}

/// 为尚未选定的集数挑选资源。
///
/// - `chosen`：已选定的集数范围与字幕组，用于跳过已有集数并计算同组连贯；
/// - 新集在等待窗口内暂不选择，除非最佳候选来自口碑字幕组或正在追的同一字幕组；
/// - 已完结番剧优先选覆盖全部缺集的合集，其余集按单集补齐。
pub fn select(p: &Prefs, candidates: &[Candidate], chosen: &[Chosen], now: DateTime<Utc>) -> Vec<Selection> {
    select_with(p, candidates, chosen, now, |_| Some(Speeds::new()))
}

// Both initial selection and each background batch must respect the
// currently missing range, including newly locked or skipped episodes.
pub(super) fn eligible_batches<'a>(p: &Prefs, candidates: &'a [Candidate], chosen: &[Chosen]) -> Vec<&'a Candidate> {
    let Some(total) = p.total_eps.filter(|&t| p.completed && t > 0) else {
        return Vec::new();
    };
    let mut missing = (1..=total).filter(|e| !chosen.iter().any(|c| (c.from..=c.to).contains(e)));
    let Some(first) = missing.next() else { return Vec::new() };
    let last = missing.next_back().unwrap_or(first);
    candidates
        .iter()
        .filter(|c| c.is_batch && acceptable(p, c) && !degraded(p, c))
        .filter(|c| {
            matches!((c.episode,c.ep_to),(Some(a),Some(b)) if a<=first && last<=b &&
             !chosen.iter().any(|ch| ch.locked && ch.to>=a && ch.from<=b))
        })
        .collect()
}

pub fn select_with(
    p: &Prefs,
    candidates: &[Candidate],
    chosen: &[Chosen],
    now: DateTime<Utc>,
    mut measure: impl FnMut(&[&Candidate]) -> Option<Speeds>,
) -> Vec<Selection> {
    let mut covered: BTreeSet<u32> = chosen.iter().flat_map(|c| c.from..=c.to).collect();
    let mut group_count: HashMap<String, usize> = HashMap::new();
    for g in chosen.iter().filter_map(|c| c.group.clone()) {
        *group_count.entry(g).or_default() += 1;
    }
    let continuity = group_count
        .iter()
        .max_by_key(|(g, n)| (**n, std::cmp::Reverse((*g).clone())))
        .map(|(g, _)| g.as_str());
    let mut out = Vec::new();

    // 已完结：合集
    if p.completed
        && let Some(total) = p.total_eps.filter(|t| *t > 0)
    {
        let eligible = eligible_batches(p, candidates, chosen);
        if !eligible.is_empty() {
            let Some(speeds) = measure(&eligible) else { return out };
            if let Some((c, why)) = best(p, &eligible, continuity, &speeds, false) {
                covered.extend(c.episode.unwrap_or(1)..=c.ep_to.unwrap_or(total));
                let mut reason = vec!["合集".to_owned()];
                reason.extend(why);
                out.push(Selection {
                    id: c.id,
                    reason: reason.join(" · "),
                });
            }
        }
    }

    // 单集
    let mut by_ep: BTreeMap<u32, Vec<&Candidate>> = BTreeMap::new();
    // 超出本季集数的单集不选：多半是后续季按绝对集数发布的资源，选了会被当成本季的集数入库
    let in_season = |e: &u32| p.total_eps.filter(|t| *t > 0).is_none_or(|t| *e <= t);
    for c in candidates.iter().filter(|c| !c.is_batch) {
        if let Some(ep) = c.episode.filter(|e| !covered.contains(e) && in_season(e)) {
            by_ep.entry(ep).or_default().push(c);
        }
    }
    for list in by_ep.values() {
        let first_seen = list.iter().filter_map(|c| parse_time(&c.published_at)).min();
        let age = first_seen.map(|t| now - t);
        let mut eligible: Vec<_> = list.iter().copied().filter(|c| passes_filters(p, c) && subtitle_ok(p, c)).collect();
        if age.is_none_or(|a| a < p.wait) && p.wait > Duration::zero() {
            let trusted = |c: &Candidate| {
                c.group
                    .as_deref()
                    .is_some_and(|g| groups::tier(g) == groups::Tier::A || continuity.is_some_and(|x| x.eq_ignore_ascii_case(g)))
            };
            // Speed must not bypass the subscription's waiting window.
            if !best(p, &eligible, continuity, &Speeds::new(), false).is_some_and(|(c, _)| trusted(c)) {
                continue;
            }
            eligible.retain(|c| trusted(c));
        }
        let Some(speeds) = measure(&eligible) else { continue };
        let Some((c, why)) = best(p, &eligible, continuity, &speeds, false) else {
            continue;
        };
        out.push(Selection {
            id: c.id,
            reason: why.join(" · "),
        });
    }
    out
}

/// 换源：某集当前版本 `current` 下载停滞时挑替代版本（`candidates` 已排除当前版本与被放弃的版本）。
///
/// 只在符合用户要求的版本里挑（字幕语言、清晰度及用户开启的降级档位、字幕组、关键字），不等待窗口；
/// 没有就不换，不为换源放宽要求。同组的其他修正版（v1 ↔ v2）不算替代版本：内容相同，换了没有意义。
pub fn alternatives<'a>(p: &Prefs, current: &Candidate, candidates: &'a [Candidate]) -> Vec<&'a Candidate> {
    candidates
        .iter()
        .filter(|c| c.id != current.id && !c.is_batch && current.episode.is_some() && c.episode == current.episode && !revision(p, c, current))
        .filter(|c| passes_filters(p, c) && subtitle_ok(p, c))
        .collect()
}

#[cfg(test)]
fn fallback(p: &Prefs, current: &Candidate, candidates: &[Candidate], continuity: Option<&str>) -> Option<Selection> {
    replacement(p, &alternatives(p, current, candidates), continuity, &Speeds::new())
}

pub fn replacement(p: &Prefs, candidates: &[&Candidate], continuity: Option<&str>, speeds: &Speeds) -> Option<Selection> {
    let (c, why) = best(p, candidates, continuity, speeds, true)?;
    Some(Selection {
        id: c.id,
        reason: format!("换源 · {}", why.join(" · ")),
    })
}

/// `c` 是 `current` 的修正版（或反过来）：同一字幕组、版本号不同，字幕语言与清晰度都相同——内容基本一样
fn revision(p: &Prefs, c: &Candidate, current: &Candidate) -> bool {
    let same_group = match (c.group.as_deref(), current.group.as_deref()) {
        (Some(a), Some(b)) => a.trim().eq_ignore_ascii_case(b.trim()),
        _ => false,
    };
    same_group && c.version != current.version && c.subtitle == current.subtitle && c.resolution == current.resolution && tiers(p, c) == tiers(p, current)
}

/// 洗版时新版本需要比现有版本高出的分数（约等于字幕语言从「中文」升到明确的简/繁，
/// 或小体积异常文件换成正常文件；清晰度或字幕组的小幅差异不足以触发）
pub const WASH_MARGIN: i64 = 20;

/// 洗版：已选单集出现明显更好的版本时返回替换项：得分高出 [`WASH_MARGIN`] 才替换，理由以「洗版」开头。
/// 同组的修正版（v1 → v2，字幕语言与清晰度不变）不洗：内容基本相同，重新下载没有意义。`allow_better` 为假（这一集已洗过）时不洗。
#[cfg(test)]
fn upgrade(p: &Prefs, current: &Candidate, candidates: &[Candidate], allow_better: bool) -> Option<Selection> {
    upgrade_with(p, current, candidates, allow_better, |_| Some(Speeds::new()))
}

pub fn upgrade_with(
    p: &Prefs,
    current: &Candidate,
    candidates: &[Candidate],
    allow_better: bool,
    measure: impl FnOnce(&[&Candidate]) -> Option<Speeds>,
) -> Option<Selection> {
    if !allow_better {
        return None;
    }
    let base = score(p, current, None).0.core;
    let eligible: Vec<_> = alternatives(p, current, candidates)
        .into_iter()
        .filter(|c| score(p, c, None).0.core - base >= WASH_MARGIN)
        .collect();
    let speeds = measure(&eligible)?;
    // Only a quality improvement can trigger a wash. Do not immediately undo
    // a speed-based choice by washing it back to a stalled or much slower one.
    let previous = speeds.get(&current.id).filter(|s| !s.quiet).map_or(0, |s| s.rate);
    let eligible: Vec<_> = eligible
        .into_iter()
        .filter(|c| speeds.is_empty() || speeds.get(&c.id).is_some_and(|s| !s.quiet && s.rate > 0 && s.rate >= previous / 2))
        .collect();
    let (c, why) = best(p, &eligible, None, &speeds, false)?;
    Some(Selection {
        id: c.id,
        reason: format!("洗版 · {}", why.join(" · ")),
    })
}

/// `max_by` 的次序：同分时先发布的更优（返回 Greater 表示 a 更优）
fn later_first(a: &Candidate, b: &Candidate) -> std::cmp::Ordering {
    match (parse_time(&a.published_at), parse_time(&b.published_at)) {
        (Some(x), Some(y)) => y.cmp(&x).then(b.id.cmp(&a.id)),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => b.id.cmp(&a.id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-10-20T00:00:00Z").expect("t").with_timezone(&Utc)
    }

    fn prefs() -> Prefs {
        Prefs {
            resolution: Resolution::P1080,
            subtitle: SubtitleLanguage::ZhHans,
            group: None,
            version: None,
            include: vec![],
            include_any: false,
            exclude: vec![],
            resolution_fallback: vec![],
            subtitle_fallback: vec![],
            wait: Duration::zero(),
            completed: false,
            total_eps: Some(12),
        }
    }

    fn c(id: i64, group: &str, ep: u32, res: &str, sub: &str, at: &str) -> Candidate {
        Candidate {
            id,
            title: format!("[{group}] Title [{ep:02}][{res}]"),
            group: Some(group.into()),
            episode: Some(ep),
            resolution: Some(res.into()).filter(|s: &String| !s.is_empty()),
            subtitle: Some(sub.into()).filter(|s: &String| !s.is_empty()),
            version: 1,
            published_at: Some(format!("{at}T00:00:00Z")),
            ..Candidate::default()
        }
    }

    fn ids(v: Vec<Selection>) -> Vec<i64> {
        v.into_iter().map(|s| s.id).collect()
    }

    fn rates(samples: &[(i64, i64, bool)]) -> Speeds {
        samples.iter().map(|&(id, kib, quiet)| (id, Speed { rate: kib * 1024, quiet })).collect()
    }

    #[test]
    fn measuring_never_relaxes_pins_or_confuses_pending_with_disabled() {
        let mut p = prefs();
        p.group = Some("A".into());
        let list = vec![
            c(1, "A", 1, "1080p", "zh-Hans", "2026-10-01"),
            c(2, "B", 1, "1080p", "zh-Hans", "2026-10-02"),
            c(3, "A", 1, "720p", "zh-Hans", "2026-10-03"),
        ];
        assert!(
            select_with(&p, &list, &[], now(), |group| {
                assert_eq!(group.iter().map(|c| c.id).collect::<Vec<_>>(), vec![1]);
                None
            })
            .is_empty()
        );
        assert_eq!(ids(select(&p, &list, &[], now())), vec![1]);
        assert!(select_with(&p, &list, &[], now(), |_| Some(rates(&[(1, 0, false), (2, 8192, false)]))).is_empty());
    }

    #[test]
    fn speed_outweighs_revision_and_stale_burst_but_preserves_quality_at_similar_rates() {
        let mut p = prefs();
        p.resolution_fallback.push("720p");
        let mut a = c(1, "A", 1, "1080p", "zh-Hans", "2026-10-01");
        a.version = 2;
        let list = vec![a, c(2, "B", 1, "1080p", "zh-Hans", "2026-10-02"), c(3, "C", 1, "720p", "zh-Hans", "2026-10-03")];
        let pick = |s: Speeds| ids(select_with(&p, &list, &[], now(), |_| Some(s.clone())));
        assert_eq!(pick(rates(&[(1, 512, false), (2, 1500, false), (3, 2100, false)])), vec![2]);
        assert_eq!(pick(rates(&[(1, 512, false), (2, 512, false), (3, 700, false)])), vec![1]);
        assert_eq!(pick(rates(&[(1, 0, false), (2, 2500, true), (3, 900, false)])), vec![3]);
        assert_eq!(pick(rates(&[(1, 1, false), (2, 0, false), (3, 900, false)])), vec![3]);
        assert!(pick(rates(&[(1, 0, false), (2, 0, false), (3, 0, false)])).is_empty());
    }

    #[test]
    fn switch_uses_fastest_active_eligible_alternative_only() {
        let p = prefs();
        let cur = c(1, "A", 1, "1080p", "zh-Hans", "2026-10-01");
        let mut v2 = cur.clone();
        v2.id = 2;
        v2.version = 2;
        let pool = vec![
            v2,
            c(3, "B", 1, "1080p", "zh-Hans", "2026-10-02"),
            c(4, "C", 1, "1080p", "zh-Hans", "2026-10-03"),
            c(5, "D", 1, "720p", "zh-Hans", "2026-10-03"),
        ];
        let group = alternatives(&p, &cur, &pool);
        assert_eq!(group.iter().map(|c| c.id).collect::<Vec<_>>(), vec![3, 4]);
        let result = replacement(&p, &group, Some("B"), &rates(&[(3, 2300, false), (4, 2700, false)])).unwrap();
        assert_eq!(result.id, 4);
        assert!(result.reason.starts_with("换源") && result.reason.contains("实测均速"));
        assert!(replacement(&p, &group, None, &rates(&[(3, 0, false), (4, 2700, true)])).is_none());
    }

    #[test]
    fn wash_needs_transfer_evidence_in_addition_to_quality() {
        let mut p = prefs();
        p.resolution_fallback.push("720p");
        let cur = c(1, "A", 1, "720p", "zh-Hans", "2026-10-01");
        let pool = [c(2, "B", 1, "1080p", "zh-Hans", "2026-10-02")];
        for (rate, quiet, ok) in [(0, false, false), (200, false, false), (2000, true, false), (1400, false, true)] {
            assert_eq!(
                upgrade_with(&p, &cur, &pool, true, |_| Some(rates(&[(1, 1500, false), (2, rate, quiet)]))).is_some(),
                ok
            );
        }
    }

    #[test]
    fn one_per_episode_respecting_preferences() {
        let list = vec![
            c(1, "A", 1, "1080p", "zh-Hant", "2026-10-01"),
            c(2, "B", 1, "1080p", "zh-Hans", "2026-10-02"),
            c(3, "C", 1, "720p", "zh-Hans", "2026-10-01"),
            c(4, "B", 2, "1080p", "zh-Hans", "2026-10-09"),
            c(5, "D", 2, "1080p", "zh-Hans", "2026-10-08"),
        ];
        // ep1: 只有 B 满足；ep2: D 更早发布
        assert_eq!(ids(select(&prefs(), &list, &[], now())), vec![2, 5]);
    }

    #[test]
    fn episodes_beyond_season_are_not_chosen() {
        let list = vec![c(1, "A", 12, "1080p", "zh-Hans", "2026-10-01"), c(2, "A", 13, "1080p", "zh-Hans", "2026-10-01")];
        assert_eq!(ids(select(&prefs(), &list, &[], now())), vec![1], "本季 12 集，第 13 集属于后续季");
        let unknown = Prefs { total_eps: None, ..prefs() };
        assert_eq!(ids(select(&unknown, &list, &[], now())), vec![1, 2], "集数未知时不限制");
    }

    #[test]
    fn subtitle_language_outranks_version() {
        let hans = c(1, "A", 3, "1080p", "zh-Hans", "2026-10-01");
        let mut zh_v2 = c(2, "A", 3, "1080p", "zh", "2026-10-01");
        zh_v2.version = 2;
        assert_eq!(ids(select(&prefs(), &[hans.clone(), zh_v2.clone()], &[], now())), vec![1]);
        // 同组修正版不能把明确的简体换成未区分简繁的中文
        assert!(upgrade(&prefs(), &hans, &[zh_v2], true).is_none());
    }

    #[test]
    fn prefers_group_already_chosen() {
        let list = vec![c(4, "B", 2, "1080p", "zh-Hans", "2026-10-09"), c(5, "D", 2, "1080p", "zh-Hans", "2026-10-08")];
        let chosen = [Chosen {
            from: 1,
            to: 1,
            group: Some("B".into()),
            locked: false,
        }];
        let sel = select(&prefs(), &list, &chosen, now());
        assert_eq!(ids(sel.clone()), vec![4]);
        assert!(sel[0].reason.contains("同组连贯"));
    }

    #[test]
    fn unknown_subtitle_is_never_chosen_by_default() {
        let list = vec![c(1, "Raws", 1, "1080p", "", "2026-10-01")];
        assert!(select(&prefs(), &list, &[], now()).is_empty(), "生肉/英字不能被当作合格资源");

        // 把未标注字幕加入降级顺序：没有中字时立即使用
        let mut p = prefs();
        p.subtitle_fallback = vec!["unknown"];
        assert_eq!(ids(select(&p, &list, &[], now())), vec![1]);
        // 有中字时绝不使用未标注资源
        let mixed = vec![c(1, "Raws", 1, "1080p", "", "2026-10-01"), c(2, "B", 1, "1080p", "zh-Hans", "2026-10-02")];
        assert_eq!(ids(select(&p, &mixed, &[], now())), vec![2]);
    }

    #[test]
    fn equal_targets_prefer_continuity_then_smaller_size() {
        // 字幕语言、清晰度、版本一致：口碑、字幕形式等细项不参与比较，挑体积小的
        let mut a = c(1, "无名组", 1, "1080p", "zh-Hans", "2026-10-01");
        a.sub_format = Some("embedded".into());
        a.size = Some(400 << 20);
        let mut b = c(2, "LoliHouse", 1, "1080p", "zh-Hans", "2026-10-02");
        b.sub_format = Some("internal".into());
        b.size = Some(1200 << 20);
        assert_eq!(ids(select(&prefs(), &[a.clone(), b.clone()], &[], now())), vec![1]);
        b.size = Some(300 << 20);
        let sel = select(&prefs(), &[a.clone(), b.clone()], &[], now());
        assert_eq!(ids(sel.clone()), vec![2]);
        assert_eq!(sel[0].reason, "口碑字幕组 · 简体内封 · 1080p");
        // 洗版用同一把尺子：口碑、内封、BD 这些细项不会把刚选的小体积版本换成大的
        let mut bd = b.clone();
        bd.size = Some(1200 << 20);
        bd.source = Some("bdrip".into());
        assert!(upgrade(&prefs(), &a, &[bd], true).is_none());
        // 体积未知的排在已知体积之后
        b.size = None;
        assert_eq!(ids(select(&prefs(), &[a.clone(), b.clone()], &[], now())), vec![1]);
        // 同组连贯优先于体积
        let chosen = [Chosen {
            from: 0,
            to: 0,
            group: Some("LoliHouse".into()),
            locked: false,
        }];
        b.size = Some(1200 << 20);
        assert_eq!(ids(select(&prefs(), &[a.clone(), b.clone()], &chosen, now())), vec![2]);
        // 字幕语言仍然优先于体积
        let mut hant = c(3, "无名组", 1, "1080p", "zh-Hant", "2026-10-01");
        hant.size = Some(100 << 20);
        assert_eq!(ids(select(&prefs(), &[hant, b], &[], now())), vec![2]);

        // 体积异常小的资源被压低
        let mut small = c(3, "LoliHouse", 2, "1080p", "zh-Hans", "2026-10-01");
        small.size = Some(10 << 20);
        let normal = c(4, "无名组", 2, "1080p", "zh-Hans", "2026-10-02");
        assert_eq!(ids(select(&prefs(), &[small, normal], &[], now())), vec![4]);
    }

    #[test]
    fn fallback_only_switches_to_qualifying_releases() {
        let mut p = prefs();
        let cur = c(9, "Z", 3, "1080p", "zh-Hans", "2026-10-01");
        let mut hans_big = c(1, "A", 3, "1080p", "zh-Hans", "2026-10-01");
        hans_big.size = Some(900 << 20);
        let mut hans_small = c(2, "B", 3, "1080p", "zh-Hans", "2026-10-02");
        hans_small.size = Some(300 << 20);
        let hant = c(3, "C", 3, "1080p", "zh-Hant", "2026-10-01");
        let raw = c(4, "Raws", 3, "1080p", "", "2026-10-01");
        let other_ep = c(5, "B", 4, "1080p", "zh-Hans", "2026-10-01");
        // 有符合要求的：挑体积小的
        let sel = fallback(&p, &cur, &[hans_big, hans_small.clone(), hant.clone(), raw.clone(), other_ep.clone()], None).unwrap();
        assert_eq!(sel.id, 2);
        assert!(sel.reason.starts_with("换源"));
        // 只剩不符合要求的（繁体、未标注字幕）：不换，不放宽
        assert!(fallback(&p, &cur, &[hant.clone(), raw.clone(), other_ep.clone()], None).is_none());
        // 用户开启的降级档位算作符合要求：按降级顺序挑
        p.subtitle_fallback = vec!["zh-Hant", "unknown"];
        assert_eq!(fallback(&p, &cur, &[raw.clone(), hant.clone()], None).map(|s| s.id), Some(3));
        assert_eq!(fallback(&p, &cur, &[hant, raw, hans_small], None).map(|s| s.id), Some(2), "有首选时仍选首选");
        // 没有同一集的版本：不换
        assert!(fallback(&p, &cur, &[other_ep], None).is_none());
    }

    #[test]
    fn fallback_skips_revisions_of_the_same_group() {
        let p = prefs();
        let cur = c(1, "A", 3, "1080p", "zh-Hans", "2026-10-01");
        let mut v2 = c(2, "A", 3, "1080p", "zh-Hans", "2026-10-02");
        v2.version = 2;
        assert!(fallback(&p, &cur, std::slice::from_ref(&v2), None).is_none(), "v1 不换 v2");
        // 同组同版本的其他发布（如另一种封装）可以换
        let mp4 = c(3, "A", 3, "1080p", "zh-Hans", "2026-10-02");
        assert_eq!(fallback(&p, &cur, &[v2, mp4], None).map(|s| s.id), Some(3));
        // 同组不同清晰度的版本不算修正版
        let mut v2_720 = c(4, "A", 3, "720p", "zh-Hans", "2026-10-02");
        v2_720.version = 2;
        let mut p720 = prefs();
        p720.resolution_fallback = vec!["720p"];
        assert_eq!(fallback(&p720, &cur, &[v2_720], None).map(|s| s.id), Some(4));
    }

    #[test]
    fn resolution_fallback_follows_configured_order() {
        let p1080 = c(1, "A", 3, "1080p", "zh-Hans", "2026-10-01");
        let p720 = c(2, "B", 3, "720p", "zh-Hans", "2026-10-01");
        let p2160 = c(3, "C", 3, "2160p", "zh-Hans", "2026-10-01");
        // 默认只要首选：只有 2160p 时不选
        assert!(select(&prefs(), std::slice::from_ref(&p2160), &[], now()).is_empty());
        let mut p = prefs();
        p.resolution_fallback = vec!["720p", "2160p"];
        let only = select(&p, std::slice::from_ref(&p2160), &[], now());
        assert!(only[0].reason.contains("降级"), "{}", only[0].reason);
        assert_eq!(ids(only), vec![3], "只有 2160p：立即降级选用");
        assert_eq!(ids(select(&p, &[p2160.clone(), p720.clone()], &[], now())), vec![2], "720p 排在 2160p 前");
        assert_eq!(
            ids(select(&p, &[p2160.clone(), p720.clone(), p1080.clone()], &[], now())),
            vec![1],
            "有首选时不降级"
        );
        p.resolution_fallback = vec!["2160p", "720p"];
        assert_eq!(ids(select(&p, &[p2160.clone(), p720.clone()], &[], now())), vec![3]);
        // 降级档位的修正版压不过首选的原版；同组降级档位的修正版也不会把首选洗掉
        let mut p720_v3 = c(4, "A", 3, "720p", "zh-Hans", "2026-10-02");
        p720_v3.version = 3;
        assert_eq!(ids(select(&p, &[p720_v3.clone(), p1080.clone()], &[], now())), vec![1]);
        assert!(upgrade(&p, &p1080, std::slice::from_ref(&p720_v3), true).is_none());
        assert!(degraded(&p, &p2160) && !degraded(&p, &p1080));
        // 首选版本出现后洗回
        let sel = upgrade(&p, &p2160, &[p1080], true).expect("洗回首选");
        assert_eq!(sel.id, 1);
        assert!(upgrade(&p, &p2160, &[p720], true).is_none(), "不会洗到更靠后的档位");
    }

    #[test]
    fn missing_tiers_names_the_downgrades_a_candidate_needs() {
        let p = prefs();
        let mut c = c(1, "G", 1, "1080p", "zh-Hans", "2026-01-01");
        assert_eq!(missing_tiers(&p, &c), None, "本来就能选用");
        c.subtitle = None;
        assert_eq!(missing_tiers(&p, &c), Some(vec!["unknown"]));
        c.resolution = Some("720p".into());
        assert_eq!(missing_tiers(&p, &c), Some(vec!["unknown", "720p"]));
        c.resolution = Some("480p".into());
        assert_eq!(missing_tiers(&p, &c), None, "无法作为降级档位的清晰度");
        let mut excluded = p.clone();
        excluded.exclude = words("G");
        c.resolution = Some("1080p".into());
        assert_eq!(missing_tiers(&excluded, &c), None, "其他条件不满足时降级也没用");
        assert!(acceptable(&p.clone().with_downgrade(&["unknown"]), &c));
    }

    #[test]
    fn subtitle_fallback_follows_configured_order() {
        let hans = c(1, "A", 3, "1080p", "zh-Hans", "2026-10-01");
        let hant = c(2, "B", 3, "1080p", "zh-Hant", "2026-10-01");
        let raw = c(3, "Raws", 3, "1080p", "", "2026-10-01");
        let mut p = prefs();
        p.subtitle_fallback = vec!["unknown", "zh-Hant"];
        assert_eq!(ids(select(&p, &[hant.clone(), raw.clone()], &[], now())), vec![3], "按用户顺序：未标注在繁体前");
        p.subtitle_fallback = vec!["zh-Hant", "unknown"];
        assert_eq!(ids(select(&p, &[hant.clone(), raw.clone()], &[], now())), vec![2]);
        assert_eq!(ids(select(&p, &[hant.clone(), raw, hans.clone()], &[], now())), vec![1], "有简体时不降级");
        // 同组繁体修正版不会把简体洗掉
        let mut hant_v2 = c(4, "A", 3, "1080p", "zh-Hant", "2026-10-02");
        hant_v2.version = 2;
        assert!(upgrade(&p, &hans, &[hant_v2], true).is_none());
        // 先下了繁体，出现简体后洗回；首选繁体时简体是降级档位
        assert_eq!(upgrade(&p, &hant, std::slice::from_ref(&hans), true).map(|s| s.id), Some(1));
        let mut hant_first = prefs();
        hant_first.subtitle = SubtitleLanguage::ZhHant;
        assert!(select(&hant_first, std::slice::from_ref(&hans), &[], now()).is_empty());
        hant_first.subtitle_fallback = vec!["zh-Hans"];
        assert_eq!(ids(select(&hant_first, &[hans], &[], now())), vec![1]);
    }

    #[test]
    fn language_first_then_version() {
        // 同一集：繁体 v2、简体 v1、简体 v2 → 简体 v2（修正版只在同等条件下优先）
        let mut hant_v2 = c(1, "A", 5, "1080p", "zh-Hant", "2026-10-03");
        hant_v2.version = 2;
        let hans_v1 = c(2, "A", 5, "1080p", "zh-Hans", "2026-10-01");
        let mut hans_v2 = c(3, "A", 5, "1080p", "zh-Hans", "2026-10-02");
        hans_v2.version = 2;
        let sel = select(&prefs(), &[hant_v2.clone(), hans_v1.clone(), hans_v2], &[], now());
        assert_eq!(ids(sel.clone()), vec![3]);
        assert!(sel[0].reason.contains("v2"));
        // 繁体版本即使是 v2 也不会被选中
        assert_eq!(ids(select(&prefs(), &[hant_v2, hans_v1], &[], now())), vec![2]);
    }

    #[test]
    fn waits_for_better_release_unless_trusted() {
        let mut p = prefs();
        p.wait = Duration::hours(1);
        let t = |m: i64| (now() - Duration::minutes(m)).to_rfc3339();
        let mut fresh = c(1, "无名组", 3, "1080p", "zh-Hans", "2026-10-01");
        fresh.published_at = Some(t(10));
        assert!(select(&p, &[fresh.clone()], &[], now()).is_empty(), "窗口内等待");
        fresh.published_at = Some(t(90));
        assert_eq!(ids(select(&p, &[fresh.clone()], &[], now())), vec![1]);

        let mut trusted = c(2, "喵萌奶茶屋", 3, "1080p", "zh-Hans", "2026-10-01");
        trusted.published_at = Some(t(5));
        assert_eq!(ids(select(&p, &[trusted], &[], now())), vec![2], "口碑字幕组不必等");
    }

    #[test]
    fn batches_only_for_completed_series() {
        let mut batch = c(9, "LoliHouse", 1, "1080p", "zh-Hans+Hant", "2026-09-01");
        batch.is_batch = true;
        batch.ep_to = Some(12);
        let single = c(1, "A", 1, "1080p", "zh-Hans", "2026-10-01");
        let list = vec![batch, single];
        // 连载中：合集不选，单集照常
        assert_eq!(ids(select(&prefs(), &list, &[], now())), vec![1]);
        // 已完结：合集覆盖所有缺集，单集不再重复选
        let mut p = prefs();
        p.completed = true;
        let sel = select(&p, &list, &[], now());
        assert_eq!(ids(sel.clone()), vec![9]);
        assert!(sel[0].reason.starts_with("合集"));
        // 已有部分集：合集仍覆盖剩余缺集即可
        assert_eq!(
            ids(select(
                &p,
                &list,
                &[Chosen {
                    from: 1,
                    to: 3,
                    group: None,
                    locked: false
                }],
                now()
            )),
            vec![9]
        );
        // 都已选好：不再选
        assert!(
            select(
                &p,
                &list,
                &[Chosen {
                    from: 1,
                    to: 12,
                    group: None,
                    locked: false
                }],
                now()
            )
            .is_empty()
        );
        // 合集包含手动锁定的集：不选合集，缺集按单集补
        let single2 = c(2, "A", 2, "1080p", "zh-Hans", "2026-10-01");
        let list = vec![list[0].clone(), single2];
        assert_eq!(
            ids(select(
                &p,
                &list,
                &[Chosen {
                    from: 1,
                    to: 1,
                    group: None,
                    locked: true
                }],
                now()
            )),
            vec![2]
        );
    }

    #[test]
    fn explicit_group_is_exact_and_words_filter() {
        let mut p = prefs();
        p.group = Some("喵萌奶茶屋".into());
        p.exclude = words("合集, 外挂");
        let list = vec![
            c(1, "喵萌奶茶屋", 1, "1080p", "zh-Hans", "2026-10-02"),
            c(2, "LoliHouse", 1, "1080p", "zh-Hans", "2026-10-01"),
            c(3, "喵萌Production", 2, "1080p", "zh-Hans", "2026-10-01"),
        ];
        assert_eq!(ids(select(&p, &list, &[], now())), vec![1], "组名精确匹配");

        p.group = None;
        p.include = words("lolihouse");
        assert_eq!(ids(select(&p, &list, &[], now())), vec![2]);

        // 任一：满足其中一个包含词即可
        p.include = words("lolihouse 喵萌奶茶屋");
        assert!(ids(select(&p, &list, &[], now())).is_empty(), "默认需全部满足");
        p.include_any = true;
        assert_eq!(
            ids(select(&p, &list, &[], now())),
            vec![2],
            "第 1 集两个都满足，第 2 集的喵萌Production 都不满足"
        );
    }

    #[test]
    fn words_support_regex_with_separators() {
        let w = words("合集, /\\[(?:1080|720)p, ?hevc\\]/ 外挂");
        assert_eq!(w.len(), 3);
        assert!(matches!(&w[1], WordRule::Regex(_)));
        assert!(w[1].matches("[lolihouse] 番 [1080p, hevc]"));
        assert!(w[1].matches("[720P,HEVC]".to_lowercase().as_str()));
        assert!(!w[1].matches("[2160p hevc]"));
        assert!(w[0].matches("第01-12集 合集"));
        // 单独的 / 或不闭合的 / 按普通词处理
        assert!(matches!(&words("/abc")[0], WordRule::Plain(x) if x == "/abc"));
        assert!(matches!(&words("a/b/")[0], WordRule::Plain(x) if x == "a/b/"));
        assert!(parse_words("/(unclosed/").is_err());
        assert!(words("/(unclosed/").is_empty());
    }

    #[test]
    fn unknown_resolution_ranked_lower() {
        let list = vec![c(1, "A", 1, "", "zh-Hans", "2026-10-01"), c(2, "B", 1, "1080p", "zh-Hans", "2026-10-05")];
        assert_eq!(ids(select(&prefs(), &list, &[], now())), vec![2]);
        let mut p = prefs();
        p.resolution = Resolution::Any;
        p.subtitle = SubtitleLanguage::Any;
        assert_eq!(ids(select(&p, &list, &[], now())), vec![2]);
    }

    #[test]
    fn upgrades_only_to_clearly_better_version() {
        let p = prefs();
        let cur = c(1, "G", 3, "1080p", "zh", "2026-10-01");
        let mut v2 = c(2, "G", 3, "1080p", "zh", "2026-10-02");
        v2.version = 2;
        let hans = c(3, "H", 3, "1080p", "zh-Hans", "2026-10-02");
        let slightly = c(4, "nekomoe", 3, "1080p", "zh", "2026-10-02");
        let other_ep = c(5, "H", 4, "1080p", "zh-Hans", "2026-10-02");
        assert!(upgrade(&p, &cur, std::slice::from_ref(&v2), true).is_none(), "同组修正版不洗");
        let mut other_v2 = c(7, "K", 3, "1080p", "zh", "2026-10-02");
        other_v2.version = 2;
        assert!(upgrade(&p, &cur, &[other_v2], true).is_none(), "其他组的 v2 也不因版本号洗版");
        // 同组但字幕语言更好的版本照常洗（降级档位也靠它洗回）
        let mut v2_hans = c(6, "G", 3, "1080p", "zh-Hans", "2026-10-02");
        v2_hans.version = 2;
        assert_eq!(upgrade(&p, &cur, &[v2_hans], true).map(|s| s.id), Some(6));
        let pick = upgrade(&p, &cur, &[v2, hans.clone(), slightly.clone(), other_ep], true).expect("pick");
        assert_eq!((pick.id, pick.reason.starts_with("洗版")), (3, true));
        assert!(upgrade(&p, &cur, &[slightly], true).is_none(), "小幅提升不洗版");
        assert!(upgrade(&p, &cur, &[hans], false).is_none(), "已洗过一次");
    }

    #[test]
    fn degraded_batches_do_not_block_preferred_episodes() {
        let mut p = prefs();
        p.completed = true;
        p.total_eps = Some(3);
        p.resolution_fallback = vec!["720p"];
        p.subtitle_fallback = vec!["unknown"];
        let mut batch = c(9, "Raws", 1, "720p", "", "2026-10-01");
        batch.is_batch = true;
        batch.ep_to = Some(3);
        let list = vec![
            c(1, "A", 1, "1080p", "zh-Hans", "2026-10-01"),
            c(2, "A", 2, "1080p", "zh-Hans", "2026-10-01"),
            c(3, "A", 3, "1080p", "zh-Hans", "2026-10-01"),
            batch,
        ];
        assert_eq!(ids(select(&p, &list, &[], now())), vec![1, 2, 3]);
    }
}
