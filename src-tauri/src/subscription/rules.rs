//! 下载规则：从候选资源中为每一集挑选唯一的最佳版本。纯函数，便于测试。
//!
//! 硬条件：中文字幕（或用户允许的未标注字幕兜底）、清晰度不冲突、字幕组与关键字过滤、单集/合集规则。
//! 比较：字幕语言 > 修正版 > 清晰度（体积异常小扣分）；同分时同组连贯 > 体积小 > 先发布。口碑、字幕形式、来源只写进理由。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{DateTime, Duration, Utc};

use super::groups;
use crate::config::{Resolution, SubtitleLanguage};

/// 某集一直没有中文字幕资源时，等待多久才允许未标注字幕的资源
pub const UNKNOWN_SUBTITLE_WAIT_HOURS: i64 = 24;

#[derive(Debug, Clone)]
pub struct Prefs {
    pub resolution: Resolution,
    pub subtitle: SubtitleLanguage,
    /// 用户指定的字幕组（精确匹配，忽略大小写）
    pub group: Option<String>,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub allow_unknown_subtitle: bool,
    /// 新集首次出现后等待更好版本的时间
    pub wait: Duration,
    /// 已完结：允许选择覆盖全部缺集的合集
    pub completed: bool,
    pub total_eps: Option<u32>,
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

/// 将「a, b c」形式的关键字拆分为列表。
pub fn split_words(s: &str) -> Vec<String> {
    s.split([',', '，', ' ', '\n'])
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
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

/// 字幕语言是否满足偏好。`None` 表示未标注字幕，只有 `unknown_ok` 时才接受。
fn subtitle_ok(p: &Prefs, c: &Candidate, unknown_ok: bool) -> bool {
    match (p.subtitle, c.subtitle.as_deref()) {
        (_, None) => unknown_ok,
        (SubtitleLanguage::ZhHans, Some("zh-Hant")) | (SubtitleLanguage::ZhHant, Some("zh-Hans")) => false,
        _ => true,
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

/// 硬性条件（不含字幕语言与单集/合集规则，由调用方组合）。
fn passes_filters(p: &Prefs, c: &Candidate) -> bool {
    let title = c.title.to_lowercase();
    if p.exclude.iter().any(|w| title.contains(w)) || !p.include.iter().all(|w| title.contains(w)) {
        return false;
    }
    if let (Some(want), Some(got)) = (resolution_str(p.resolution), c.resolution.as_deref()) {
        if want != got {
            return false;
        }
    }
    if let Some(group) = p.group.as_deref().map(str::trim).filter(|g| !g.is_empty()) {
        if !c.group.as_deref().is_some_and(|g| g.trim().eq_ignore_ascii_case(group)) {
            return false;
        }
    }
    true
}

/// 候选的得分：只计用户关心的目标（字幕语言、清晰度、修正版，异常小的文件扣分）。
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
    // 修正版明显优于原版（仅次于字幕语言）
    if c.version >= 2 {
        s += 35 * i64::from((c.version - 1).min(2));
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

/// 为尚未选定的集数挑选资源。
///
/// - `chosen`：已选定的集数范围与字幕组，用于跳过已有集数并计算同组连贯；
/// - 新集在等待窗口内暂不选择，除非最佳候选来自口碑字幕组或正在追的同一字幕组；
/// - 已完结番剧优先选覆盖全部缺集的合集，其余集按单集补齐。
pub fn select(p: &Prefs, candidates: &[Candidate], chosen: &[Chosen], now: DateTime<Utc>) -> Vec<Selection> {
    let mut covered: BTreeSet<u32> = chosen.iter().flat_map(|c| c.from..=c.to).collect();
    let locked: BTreeSet<u32> = chosen.iter().filter(|c| c.locked).flat_map(|c| c.from..=c.to).collect();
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
    if p.completed {
        if let Some(total) = p.total_eps.filter(|t| *t > 0) {
            let missing: Vec<u32> = (1..=total).filter(|e| !covered.contains(e)).collect();
            if !missing.is_empty() {
                let best = candidates
                    .iter()
                    .filter(|c| c.is_batch && passes_filters(p, c) && subtitle_ok(p, c, false))
                    // 合集要覆盖全部缺集，且不能包含手动锁定的集：下载整个合集会在整理时替换掉用户选的版本
                    .filter(|c| {
                        matches!((c.episode, c.ep_to), (Some(a), Some(b))
                            if missing.iter().all(|e| (a..=b).contains(e)) && !locked.iter().any(|e| (a..=b).contains(e)))
                    })
                    .map(|c| (c, score(p, c, continuity)))
                    .max_by(|(a, (sa, _)), (b, (sb, _))| pick_order((a, *sa), (b, *sb)));
                if let Some((c, (_, why))) = best {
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
        let usable: Vec<&&Candidate> = list.iter().filter(|c| passes_filters(p, c)).collect();
        let has_chinese = usable.iter().any(|c| subtitle_ok(p, c, false));
        let unknown_ok = p.allow_unknown_subtitle && !has_chinese && age.is_some_and(|a| a >= Duration::hours(UNKNOWN_SUBTITLE_WAIT_HOURS));
        let best = usable
            .into_iter()
            .filter(|c| subtitle_ok(p, c, unknown_ok))
            .map(|c| (*c, score(p, c, continuity)))
            .max_by(|(a, (sa, _)), (b, (sb, _))| pick_order((a, *sa), (b, *sb)));
        let Some((c, (_, why))) = best else { continue };

        // 等待窗口：口碑字幕组或同组的版本到了就不必再等
        let trusted = c
            .group
            .as_deref()
            .is_some_and(|g| groups::tier(g) == groups::Tier::A || continuity.is_some_and(|x| x.eq_ignore_ascii_case(g)));
        if !trusted && age.is_none_or(|a| a < p.wait) && p.wait > Duration::zero() {
            continue;
        }
        out.push(Selection {
            id: c.id,
            reason: why.join(" · "),
        });
    }
    out
}

/// 换源：某集当前版本下载太慢时挑替代版本（`candidates` 已排除当前版本与被放弃的版本）。
///
/// 先按正常规则从符合要求的版本里挑（不等待窗口）；没有就放宽要求（字幕语言、清晰度、字幕组、关键字都不限），
/// 仍按得分、同组、体积排序，宁可降级也要能看。返回的布尔值表示是否降级。
pub fn fallback(p: &Prefs, episode: u32, candidates: &[Candidate], continuity: Option<&str>) -> Option<(Selection, bool)> {
    let same_ep: Vec<&Candidate> = candidates.iter().filter(|c| !c.is_batch && c.episode == Some(episode)).collect();
    fn best<'a>(p: &Prefs, pool: Vec<&'a Candidate>, continuity: Option<&str>) -> Option<(&'a Candidate, (Score, Vec<String>))> {
        pool.into_iter()
            .map(|c| (c, score(p, c, continuity)))
            .max_by(|(a, (sa, _)), (b, (sb, _))| pick_order((a, *sa), (b, *sb)))
    }
    let strict = same_ep
        .iter()
        .copied()
        .filter(|c| passes_filters(p, c) && subtitle_ok(p, c, p.allow_unknown_subtitle))
        .collect();
    let (pick, relaxed) = match best(p, strict, continuity) {
        Some(b) => (b, false),
        None => (best(p, same_ep, continuity)?, true),
    };
    let (c, (_, why)) = pick;
    let kind = if relaxed { "降级换源" } else { "换源" };
    Some((
        Selection {
            id: c.id,
            reason: format!("{kind} · {}", why.join(" · ")),
        },
        relaxed,
    ))
}

/// 洗版时新版本需要比现有版本高出的分数（约等于字幕语言从「中文」升到明确的简/繁，
/// 或小体积异常文件换成正常文件；清晰度或字幕组的小幅差异不足以触发）
pub const WASH_MARGIN: i64 = 20;

/// 洗版：已选单集出现更好的版本时返回替换项。
///
/// - 同组更高版本（v2、v3）总是替换，理由以「修正版」开头；
/// - `allow_better` 时，其他版本得分高出 [`WASH_MARGIN`] 才替换，理由以「洗版」开头。
pub fn upgrade(p: &Prefs, current: &Candidate, candidates: &[Candidate], allow_better: bool) -> Option<Selection> {
    let ep = current.episode?;
    // 与自动挑选同一把尺子：口碑、字幕形式等细项不触发洗版，避免刚选的小体积版本又被换成大的
    let base = score(p, current, None).0.core;
    let same_group = |c: &Candidate| match (c.group.as_deref(), current.group.as_deref()) {
        (Some(a), Some(b)) => a.trim().eq_ignore_ascii_case(b.trim()),
        _ => false,
    };
    candidates
        .iter()
        .filter(|c| c.id != current.id && !c.is_batch && c.episode == Some(ep))
        .filter(|c| passes_filters(p, c) && subtitle_ok(p, c, false))
        .filter_map(|c| {
            let (s, why) = score(p, c, None);
            let s = s.core;
            // 修正版不能以字幕语言降级为代价
            let fix = same_group(c) && c.version > current.version && subtitle_rank(c) >= subtitle_rank(current);
            let kind = if fix {
                "修正版"
            } else if allow_better && s - base >= WASH_MARGIN {
                "洗版"
            } else {
                return None;
            };
            Some((c, s + if fix { 1000 } else { 0 }, format!("{kind} · {}", why.join(" · "))))
        })
        .max_by(|(a, sa, _), (b, sb, _)| sa.cmp(sb).then_with(|| later_first(a, b)))
        .map(|(c, _, reason)| Selection { id: c.id, reason })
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
            include: vec![],
            exclude: vec![],
            allow_unknown_subtitle: false,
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

        // 开启兜底：等待 24 小时仍无中字才使用
        let mut p = prefs();
        p.allow_unknown_subtitle = true;
        assert_eq!(ids(select(&p, &list, &[], now())), vec![1]);
        let mut fresh = c(1, "Raws", 1, "1080p", "", "2026-10-19");
        fresh.published_at = Some("2026-10-19T12:00:00Z".into());
        let fresh = vec![fresh];
        assert!(select(&p, &fresh, &[], now()).is_empty());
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
    fn fallback_prefers_qualifying_then_relaxes() {
        let p = prefs();
        let mut hans_big = c(1, "A", 3, "1080p", "zh-Hans", "2026-10-01");
        hans_big.size = Some(900 << 20);
        let mut hans_small = c(2, "B", 3, "1080p", "zh-Hans", "2026-10-02");
        hans_small.size = Some(300 << 20);
        let hant = c(3, "C", 3, "1080p", "zh-Hant", "2026-10-01");
        let raw = c(4, "Raws", 3, "1080p", "", "2026-10-01");
        let other_ep = c(5, "B", 4, "1080p", "zh-Hans", "2026-10-01");
        // 有符合要求的：挑体积小的，不降级
        let (sel, relaxed) = fallback(&p, 3, &[hans_big.clone(), hans_small, hant.clone(), raw.clone(), other_ep.clone()], None).unwrap();
        assert_eq!((sel.id, relaxed), (2, false));
        assert!(sel.reason.starts_with("换源"));
        // 只剩不符合要求的：降级，中文字幕仍优先于未标注
        let (sel, relaxed) = fallback(&p, 3, &[hant, raw.clone(), other_ep.clone()], None).unwrap();
        assert_eq!((sel.id, relaxed), (3, true));
        assert!(sel.reason.starts_with("降级换源"));
        assert_eq!(fallback(&p, 3, &[raw], None).map(|(s, r)| (s.id, r)), Some((4, true)));
        // 没有同一集的版本：不换
        assert!(fallback(&p, 3, &[other_ep], None).is_none());
        let _ = hans_big;
    }

    #[test]
    fn language_first_then_version() {
        // 同一集：繁体 v2、简体 v1、简体 v2 → 简体 v2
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
        p.exclude = split_words("合集, 外挂");
        let list = vec![
            c(1, "喵萌奶茶屋", 1, "1080p", "zh-Hans", "2026-10-02"),
            c(2, "LoliHouse", 1, "1080p", "zh-Hans", "2026-10-01"),
            c(3, "喵萌Production", 2, "1080p", "zh-Hans", "2026-10-01"),
        ];
        assert_eq!(ids(select(&p, &list, &[], now())), vec![1], "组名精确匹配");

        p.group = None;
        p.include = split_words("lolihouse");
        assert_eq!(ids(select(&p, &list, &[], now())), vec![2]);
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
    fn upgrades_to_fix_or_clearly_better_version() {
        let p = prefs();
        let mut cur = c(1, "G", 3, "1080p", "zh", "2026-10-01T00:00:00Z");
        let mut v2 = c(2, "G", 3, "1080p", "zh", "2026-10-02T00:00:00Z");
        v2.version = 2;
        let hans = c(3, "H", 3, "1080p", "zh-Hans", "2026-10-02T00:00:00Z");
        let slightly = c(4, "nekomoe", 3, "1080p", "zh", "2026-10-02T00:00:00Z");
        let other_ep = c(5, "H", 4, "1080p", "zh-Hans", "2026-10-02T00:00:00Z");
        let all = vec![v2.clone(), hans.clone(), slightly.clone(), other_ep];
        let pick = upgrade(&p, &cur, &all, true).expect("pick");
        assert_eq!(pick.id, 2, "同组修正版优先");
        assert!(pick.reason.starts_with("修正版"));
        let pick = upgrade(&p, &cur, &[hans.clone(), slightly.clone()], true).expect("pick");
        assert_eq!((pick.id, pick.reason.starts_with("洗版")), (3, true));
        assert!(upgrade(&p, &cur, &[slightly], true).is_none(), "小幅提升不洗版");
        assert!(upgrade(&p, &cur, std::slice::from_ref(&hans), false).is_none(), "已洗过一次");
        cur.version = 2;
        assert!(upgrade(&p, &cur, &[v2], true).is_none());
    }
}
