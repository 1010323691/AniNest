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
}

/// 聚合输入：(组名, 集数或合集结束集, 发布时间, 清晰度, 字幕)
pub type GroupRow = (String, Option<i64>, Option<String>, Option<String>, Option<String>);

/// 按字幕组聚合资源
pub fn summarize(rows: &[GroupRow]) -> Vec<GroupSummary> {
    let mut out: Vec<GroupSummary> = Vec::new();
    for (name, ep, at, res, sub) in rows {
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
                });
                out.last_mut().expect("pushed")
            }
        };
        entry.release_count += 1;
        entry.latest_episode = entry.latest_episode.max(*ep);
        if at.is_some() && *at > entry.last_published_at {
            entry.last_published_at = at.clone();
        }
        for (list, v) in [(&mut entry.resolutions, res), (&mut entry.subtitles, sub)] {
            if let Some(v) = v {
                if !list.contains(v) {
                    list.push(v.clone());
                }
            }
        }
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
        let r = |g: &str, ep: i64, at: &str, res: &str| (g.to_owned(), Some(ep), Some(at.to_owned()), Some(res.to_owned()), Some("zh-Hans".to_owned()));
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
}
