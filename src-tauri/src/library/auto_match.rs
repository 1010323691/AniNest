//! 导入本地番剧后的自动匹配：本地认不出的番名拿去 Bangumi 搜索，只有结果明确时才归属，拿不准的留给用户手动匹配。

use std::path::Path;

use sqlx::SqlitePool;

use super::fsutil::sanitize_component;
use super::service::Library;
use crate::core::{AppError, AppResult};
use crate::models::anime::AnimeSummary;
use crate::providers::bangumi::Bangumi;

/// 一次导入最多联网搜索的番名数：大文件夹里认不出的太多时，余下的留给手动匹配，不长时间卡住导入
const MAX_LOOKUPS: usize = 40;

/// 自动匹配某目录下仍未识别的番剧，返回（匹配上的番剧数，仍未识别的番剧数，文件归到的番剧）
pub async fn match_imported(db: &SqlitePool, bangumi: &Bangumi, web: bool, root: &Path) -> AppResult<(usize, usize, Vec<i64>)> {
    let library = Library { db };
    let titles = library.unmatched_under(root).await?;
    let mut matched = 0;
    let mut ids = Vec::new();
    for (title, path) in titles.iter().take(MAX_LOOKUPS) {
        let film = super::service::film_key(Path::new(path));
        let name = film
            .as_ref()
            .map_or_else(|| super::service::title_without_season_group(title), |(_, leaf)| leaf.as_str());
        let (name, named_year) = super::service::split_year(name);
        let page = match bangumi.search(name, 0, web).await {
            Ok(page) => page,
            // 连不上 Bangumi：不再逐个等超时，剩下的都留给手动匹配
            Err(e @ AppError::Network(_)) => {
                tracing::warn!(title, error = %e, "自动匹配搜索失败，其余番剧留待手动匹配");
                break;
            }
            Err(e) => {
                tracing::warn!(title, error = %e, "自动匹配搜索失败");
                continue;
            }
        };
        let Some(hit) = pick(name, named_year.or_else(|| year_in(path)), &page.items) else {
            tracing::info!(title, candidates = page.items.len(), "自动匹配没有明确结果，留待手动匹配");
            continue;
        };
        crate::subscription::service::SubscriptionService::new(db).upsert_anime(hit).await?;
        // 先解析所属系列，`Season NN` 目录才能换算到对应的那一部；失败不影响第一季的归属
        if let Err(e) = super::series::resolve(db, bangumi, hit.id).await {
            tracing::warn!(id = hit.id, error = %e, "解析番剧所属系列失败");
        }
        let assigned = library.assign_title(root, title, hit.id).await?;
        if !assigned.is_empty() {
            tracing::info!(title, id = hit.id, "导入时自动匹配");
            matched += 1;
            ids.extend(assigned);
        }
    }
    let left = library.unmatched_under(root).await?.len();
    Ok((matched, left, ids))
}

/// 从搜索结果里挑出唯一明确的条目：先找番名（中文名或原名）完全一致的，再找条目名包含本地番名的
/// （反过来不行：本地「某番 第二季」包含第一季的名字，会被错归到第一季）；
/// 同名的有多部时用目录里的年份 `(2023)` 区分，仍不止一部就不猜
fn pick<'a>(title: &str, year: Option<&str>, items: &'a [AnimeSummary]) -> Option<&'a AnimeSummary> {
    let key = normalize(title);
    if key.chars().count() < 2 {
        return None;
    }
    let names = |a: &AnimeSummary| {
        [a.name_cn.as_str(), a.name.as_str()]
            .into_iter()
            .filter(|n| !n.trim().is_empty())
            .map(normalize)
            .collect::<Vec<_>>()
    };
    let exact: Vec<_> = items.iter().filter(|a| names(a).contains(&key)).collect();
    let loose: Vec<_> = items
        .iter()
        .filter(|a| names(a).iter().any(|n| n.chars().count() >= 2 && n.contains(&key)))
        .collect();
    for group in [exact, loose] {
        let by_year: Vec<_> = match year {
            Some(y) => group
                .iter()
                .copied()
                .filter(|a| a.air_date.as_deref().is_some_and(|d| d.starts_with(y)))
                .collect(),
            None => Vec::new(),
        };
        let group = if year.is_none() {
            group
        } else if by_year.is_empty() {
            group.into_iter().filter(|a| a.air_date.is_none()).collect()
        } else {
            by_year
        };
        match group.as_slice() {
            [one] => return Some(one),
            [] => continue,
            _ => return None,
        }
    }
    None
}

/// 路径里番剧目录的年份：`番名 (2023)/…`
fn year_in(path: &str) -> Option<&str> {
    Path::new(path).components().rev().find_map(|c| {
        let s = c.as_os_str().to_str()?;
        let head = s.trim_end().strip_suffix(')')?;
        let (_, year) = head.rsplit_once(" (")?;
        (year.len() == 4 && year.chars().all(|c| c.is_ascii_digit())).then_some(year)
    })
}

fn normalize(s: &str) -> String {
    sanitize_component(s)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anime(id: i64, name: &str, name_cn: &str, date: &str) -> AnimeSummary {
        AnimeSummary {
            id,
            name: name.into(),
            name_cn: name_cn.into(),
            cover: None,
            air_date: Some(date.into()),
            air_weekday: None,
            score: None,
            rank: None,
            eps: None,
            platform: None,
            popularity: 0,
            airing: None,
        }
    }

    #[test]
    fn exact_name_wins_over_sequels() {
        let items = [
            anime(2, "葬送のフリーレン 第2期", "葬送的芙莉莲 第二季", "2026-01-16"),
            anime(1, "葬送のフリーレン", "葬送的芙莉莲", "2023-09-29"),
        ];
        assert_eq!(pick("葬送的芙莉莲", None, &items).map(|a| a.id), Some(1));
        assert_eq!(pick("葬送のフリーレン", None, &items).map(|a| a.id), Some(1));
    }

    #[test]
    fn ambiguous_results_are_left_for_manual_match() {
        let items = [anime(1, "Fate/stay night", "", "2006-01-06"), anime(2, "Fate/stay night", "", "2014-10-04")];
        assert_eq!(pick("Fate stay night", None, &items).map(|a| a.id), None, "同名两部，没有年份不猜");
        assert_eq!(pick("Fate stay night", Some("2014"), &items).map(|a| a.id), Some(2), "目录年份可以区分");
        let loose = [anime(3, "进击的巨人 第二季", "", "2017-04-01"), anime(4, "进击的巨人 第三季", "", "2018-07-22")];
        assert_eq!(pick("进击的巨人", None, &loose).map(|a| a.id), None, "只有续作互相包含时不猜");
        assert_eq!(pick("x", None, &items).map(|a| a.id), None, "番名太短不匹配");
        let first = [anime(7, "某番", "某番", "2020-01-01")];
        assert_eq!(pick("某番 第二季", None, &first).map(|a| a.id), None, "续作目录不归到第一季");
        assert_eq!(pick("某番 S2", None, &first).map(|a| a.id), None);
    }

    #[test]
    fn unique_containment_is_accepted() {
        let items = [
            anime(5, "ぼっち・ざ・ろっく！", "孤独摇滚！", "2022-10-08"),
            anime(6, "其他", "无关", "2020-01-01"),
        ];
        assert_eq!(pick("孤独摇滚", None, &items).map(|a| a.id), Some(5));
    }

    #[test]
    fn year_comes_from_the_show_folder() {
        assert_eq!(year_in("/a/葬送的芙莉莲 (2023)/Season 01/x.mkv"), Some("2023"));
        assert_eq!(year_in("/a/葬送的芙莉莲/x.mkv"), None);
    }
}
