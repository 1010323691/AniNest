//! 字幕组：内置口碑档位表，以及按订阅聚合的字幕组概况（供「字幕组」下拉框使用）。
//!
//! 档位表只影响自动选择时的排序，不会排除任何字幕组；随版本更新维护，用户无需配置。

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Tier {
    /// 长期稳定、质量口碑好的字幕组
    A,
    /// 更新快但以搬运/转制为主，或质量参差
    B,
    #[default]
    Unknown,
}

/// 档位 A：常见的高质量字幕组（名称或其常用别名，按包含关系匹配，忽略大小写）
const TIER_A: &[&str] = &[
    "喵萌奶茶屋",
    "nekomoe",
    "lolihouse",
    "桜都字幕组",
    "sakurato",
    "北宇治字幕组",
    "千夏字幕组",
    "华盟字幕社",
    "诸神字幕组",
    "kamigami",
    "澄空学园",
    "极影字幕社",
    "动漫国字幕组",
    "幻樱字幕组",
    "悠哈璃羽字幕社",
    "雪飘工作室",
    "sweetsub",
    "拨雪寻春",
    "云光字幕组",
    "猎户手抄部",
    "织梦字幕组",
    "风之圣殿",
];

/// 档位 B：更新快的搬运/转制组
const TIER_B: &[&str] = &["ani", "skymoon-raws", "豌豆字幕组", "nc-raws", "nix-raws", "mingy"];

pub fn tier(group: &str) -> Tier {
    let g = group.trim().to_lowercase();
    if g.is_empty() {
        return Tier::Unknown;
    }
    // 「ANi」这类短名只做精确匹配，避免误中其他组名中的子串
    let matches = |names: &[&str]| names.iter().any(|n| if n.chars().count() <= 3 { g == *n } else { g.contains(n) });
    if matches(TIER_A) {
        Tier::A
    } else if matches(TIER_B) {
        Tier::B
    } else {
        Tier::Unknown
    }
}

/// 某部番在某个字幕组下的资源概况
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GroupSummary {
    pub name: String,
    pub tier: Tier,
    /// 已发布到的最新集数
    pub latest_episode: Option<i64>,
    pub last_published_at: Option<String>,
    /// 出现过的清晰度，如 ["1080p", "720p"]
    pub resolutions: Vec<String>,
    /// 出现过的字幕语言，如 ["zh-Hans+Hant"]
    pub subtitles: Vec<String>,
    pub release_count: i64,
    /// 按清晰度、字幕语言、字幕形式区分的版本（供指定字幕组时挑选）
    pub versions: Vec<GroupVersion>,
}

/// 字幕组下的一个版本：清晰度 × 字幕语言 × 字幕形式（未标注的项为空）
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GroupVersion {
    /// 存储用的键，见 [`super::rules::VersionPin::key`]
    pub key: String,
    pub resolution: Option<String>,
    pub subtitle: Option<String>,
    pub sub_format: Option<String>,
    /// 已有的集号（单集与合集展开，升序）
    pub episodes: Vec<i64>,
    pub latest_episode: Option<i64>,
    /// 有合集
    pub has_batch: bool,
    pub release_count: i64,
}

/// 聚合输入：一条资源
#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct GroupRow {
    pub group_name: String,
    pub episode: Option<i64>,
    pub ep_to: Option<i64>,
    pub published_at: Option<String>,
    pub resolution: Option<String>,
    pub subtitle: Option<String>,
    pub sub_format: Option<String>,
    pub is_batch: bool,
    /// 集号待确认：不计入版本的已有集号
    pub episode_pending: bool,
}

/// 合集展开集号的上限，防止异常范围
const MAX_SPAN: i64 = 500;

/// 按字幕组聚合资源
pub fn summarize(rows: &[GroupRow]) -> Vec<GroupSummary> {
    let mut out: Vec<GroupSummary> = Vec::new();
    for row in rows {
        let name = &row.group_name;
        let entry = match out.iter_mut().position(|g| g.name == *name) {
            Some(i) => &mut out[i],
            None => {
                out.push(GroupSummary {
                    name: name.clone(),
                    tier: tier(name),
                    latest_episode: None,
                    last_published_at: None,
                    resolutions: Vec::new(),
                    subtitles: Vec::new(),
                    release_count: 0,
                    versions: Vec::new(),
                });
                out.last_mut().expect("pushed")
            }
        };
        let last = row.ep_to.or(row.episode);
        entry.release_count += 1;
        entry.latest_episode = entry.latest_episode.max(last);
        if row.published_at.is_some() && row.published_at > entry.last_published_at {
            entry.last_published_at = row.published_at.clone();
        }
        for (list, v) in [(&mut entry.resolutions, &row.resolution), (&mut entry.subtitles, &row.subtitle)] {
            if let Some(v) = v {
                if !list.contains(v) {
                    list.push(v.clone());
                }
            }
        }
        let pin = super::rules::VersionPin {
            resolution: row.resolution.clone(),
            subtitle: row.subtitle.clone(),
            sub_format: row.sub_format.clone(),
        };
        let key = pin.key();
        let version = match entry.versions.iter_mut().position(|v| v.key == key) {
            Some(i) => &mut entry.versions[i],
            None => {
                entry.versions.push(GroupVersion {
                    key,
                    resolution: pin.resolution,
                    subtitle: pin.subtitle,
                    sub_format: pin.sub_format,
                    episodes: Vec::new(),
                    latest_episode: None,
                    has_batch: false,
                    release_count: 0,
                });
                entry.versions.last_mut().expect("pushed")
            }
        };
        version.release_count += 1;
        version.latest_episode = version.latest_episode.max(last);
        version.has_batch |= row.is_batch;
        if let Some(from) = row.episode.filter(|_| !row.episode_pending) {
            let to = row.ep_to.unwrap_or(from).clamp(from, from + MAX_SPAN);
            version.episodes.extend(from..=to);
        }
    }
    for g in &mut out {
        for v in &mut g.versions {
            v.episodes.sort_unstable();
            v.episodes.dedup();
        }
        // 集数多的在前；同集数按清晰度高、简繁标注明确的在前
        g.versions.sort_by(|a, b| {
            b.episodes
                .len()
                .cmp(&a.episodes.len())
                .then_with(|| resolution_rank(&a.resolution).cmp(&resolution_rank(&b.resolution)))
                .then_with(|| b.release_count.cmp(&a.release_count))
        });
    }
    // 进度快的在前；同进度按口碑
    out.sort_by(|a, b| {
        b.latest_episode
            .cmp(&a.latest_episode)
            .then_with(|| tier_rank(a.tier).cmp(&tier_rank(b.tier)))
            .then_with(|| b.release_count.cmp(&a.release_count))
    });
    out
}

fn resolution_rank(r: &Option<String>) -> u8 {
    match r.as_deref() {
        Some("2160p") => 0,
        Some("1080p") => 1,
        Some("720p") => 2,
        _ => 3,
    }
}

fn tier_rank(t: Tier) -> u8 {
    match t {
        Tier::A => 0,
        Tier::B => 1,
        Tier::Unknown => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers() {
        assert_eq!(tier("喵萌奶茶屋"), Tier::A);
        assert_eq!(tier("LoliHouse"), Tier::A);
        assert_eq!(tier("ANi"), Tier::B);
        assert_eq!(tier("Animation Group"), Tier::Unknown, "短名不做子串匹配");
        assert_eq!(tier(""), Tier::Unknown);
    }

    #[test]
    fn summarizes_by_group() {
        let r = |g: &str, ep: i64, at: &str, res: &str| GroupRow {
            group_name: g.to_owned(),
            episode: Some(ep),
            published_at: Some(at.to_owned()),
            resolution: Some(res.to_owned()),
            subtitle: Some("zh-Hans".to_owned()),
            ..Default::default()
        };
        let list = summarize(&[
            r("A", 3, "2026-10-03", "1080p"),
            r("A", 4, "2026-10-10", "720p"),
            r("喵萌奶茶屋", 4, "2026-10-11", "1080p"),
            r("B", 2, "2026-10-01", "1080p"),
        ]);
        assert_eq!(list.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), vec!["喵萌奶茶屋", "A", "B"]);
        assert_eq!(list[1].resolutions, vec!["1080p", "720p"]);
        assert_eq!(list[1].last_published_at.as_deref(), Some("2026-10-10"));
        assert_eq!(list[1].release_count, 2);
    }

    #[test]
    fn versions_list_episodes_per_variant() {
        let r = |ep: i64, to: Option<i64>, res: &str, fmt: Option<&str>| GroupRow {
            group_name: "A".into(),
            episode: Some(ep),
            ep_to: to,
            resolution: Some(res.into()),
            subtitle: Some("zh-Hans+Hant".into()),
            sub_format: fmt.map(Into::into),
            is_batch: to.is_some(),
            ..Default::default()
        };
        let list = summarize(&[
            r(1, None, "1080p", Some("internal")),
            r(2, None, "1080p", Some("internal")),
            r(2, None, "1080p", Some("internal")),
            r(1, Some(4), "720p", None),
            r(3, None, "1080p", Some("embedded")),
        ]);
        let v = &list[0].versions;
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].key, "720p|zh-Hans+Hant|");
        assert_eq!(v[0].episodes, vec![1, 2, 3, 4]);
        assert!(v[0].has_batch);
        assert_eq!(v[1].key, "1080p|zh-Hans+Hant|internal");
        assert_eq!(v[1].episodes, vec![1, 2]);
        assert_eq!(v[1].release_count, 3);
        assert_eq!(v[2].episodes, vec![3]);
        assert_eq!(list[0].latest_episode, Some(4));
    }
}
