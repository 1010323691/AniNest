//! 缺集提醒：按首播日与每周一集推算，播出超过 [`GRACE_DAYS`] 天仍没有选中的资源、没有下载任务、媒体库里也没有的集。
//! 只看近 [`WINDOW_DAYS`] 天内应播出的集（老番补完不打扰），每集只提醒一次（记在 `app_settings`）。
//! 推算不知道停播周，所以宽限期留得比较长；用户可在设置里关掉这类提醒。

use std::collections::{BTreeSet, HashMap};

use chrono::NaiveDate;

use crate::core::AppResult;
use crate::core::host::Host;

const GRACE_DAYS: i64 = 10;
const WINDOW_DAYS: i64 = 40;
const SEEN_KEY: &str = "notify.missingSeen";
const SEEN_CAP: usize = 1000;

/// 推算应已播出却没有着落的集
pub fn missing_episodes(air_date: NaiveDate, eps: Option<i64>, covered: &BTreeSet<i64>, today: NaiveDate) -> Vec<i64> {
    let total = eps.filter(|e| *e > 0).unwrap_or(i64::MAX).min(200);
    (1..=total)
        .map_while(|n| {
            let aired = air_date + chrono::Duration::days(7 * (n - 1));
            (aired + chrono::Duration::days(GRACE_DAYS) <= today).then_some((n, aired))
        })
        .filter(|(n, aired)| *aired >= today - chrono::Duration::days(WINDOW_DAYS) && !covered.contains(n))
        .map(|(n, _)| n)
        .collect()
}

/// 检查全部在追的番，发出缺集提醒
pub async fn check(host: &Host) -> AppResult<()> {
    if !host.settings.read().await.notification.events.episode_missing {
        return Ok(());
    }
    // （订阅, 番剧, 番名, 首播日, 总集数）
    type Row = (i64, i64, String, Option<String>, Option<i64>);
    let subs: Vec<Row> = sqlx::query_as(
        "SELECT s.id, a.id, COALESCE(NULLIF(a.name_cn, ''), a.name), a.air_date, a.eps FROM subscription s JOIN anime a ON a.id = s.anime_id
         WHERE s.status = 'active' AND a.air_date IS NOT NULL",
    )
    .fetch_all(&host.db)
    .await?;
    if subs.is_empty() {
        return Ok(());
    }
    let mut covered: HashMap<i64, BTreeSet<i64>> = HashMap::new();
    let ranges: Vec<(i64, i64, Option<i64>)> =
        sqlx::query_as("SELECT subscription_id, episode, ep_to FROM release WHERE status = 'selected' AND episode IS NOT NULL AND episode_pending = 0")
            .fetch_all(&host.db)
            .await?;
    for (sub, from, to) in ranges {
        covered.entry(sub).or_default().extend(from..=to.unwrap_or(from).min(from + 500));
    }
    let tasks: Vec<(i64, i64)> = sqlx::query_as("SELECT subscription_id, episode FROM download_task WHERE subscription_id IS NOT NULL AND episode IS NOT NULL")
        .fetch_all(&host.db)
        .await?;
    for (sub, ep) in tasks {
        covered.entry(sub).or_default().insert(ep);
    }
    let files: Vec<(i64, i64)> = sqlx::query_as("SELECT anime_id, episode FROM media_file WHERE anime_id IS NOT NULL AND episode IS NOT NULL AND missing = 0")
        .fetch_all(&host.db)
        .await?;
    let mut by_anime: HashMap<i64, BTreeSet<i64>> = HashMap::new();
    for (anime, ep) in files {
        by_anime.entry(anime).or_default().insert(ep);
    }

    let mut seen = load_seen(host).await;
    let today = chrono::Local::now().date_naive();
    let mut changed = false;
    for (sub, anime_id, title, air_date, eps) in subs {
        let Some(air) = air_date.as_deref().and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) else {
            continue;
        };
        let mut have = covered.remove(&sub).unwrap_or_default();
        have.extend(by_anime.get(&anime_id).into_iter().flatten().copied());
        let fresh: Vec<i64> = missing_episodes(air, eps, &have, today)
            .into_iter()
            .filter(|ep| {
                let key = format!("{sub}:{ep}");
                if seen.contains(&key) {
                    return false;
                }
                seen.push(key);
                true
            })
            .collect();
        if !fresh.is_empty() {
            changed = true;
            super::episode_missing(title, fresh);
        }
    }
    if changed {
        let start = seen.len().saturating_sub(SEEN_CAP);
        let value = serde_json::to_string(&seen[start..]).unwrap_or_default();
        sqlx::query(
            "INSERT INTO app_settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
        )
        .bind(SEEN_KEY)
        .bind(value)
        .execute(&host.db)
        .await?;
    }
    Ok(())
}

async fn load_seen(host: &Host) -> Vec<String> {
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM app_settings WHERE key = ?")
        .bind(SEEN_KEY)
        .fetch_optional(&host.db)
        .await
        .ok()
        .flatten();
    row.and_then(|(v,)| serde_json::from_str(&v).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn predicts_missing_episodes_with_grace_and_window() {
        let air = d("2026-10-01");
        let today = d("2026-10-31"); // 第 1–4 集已播；第 4 集（10-22）未过宽限期
        let none = BTreeSet::new();
        assert_eq!(missing_episodes(air, Some(12), &none, today), vec![1, 2, 3]);
        let have: BTreeSet<i64> = [1, 3].into();
        assert_eq!(missing_episodes(air, Some(12), &have, today), vec![2]);
        // 超出窗口的老集不提醒
        assert_eq!(missing_episodes(air, Some(12), &none, d("2026-12-20")), vec![7, 8, 9, 10, 11]);
        // 未开播、已全部有着落
        assert!(missing_episodes(d("2027-01-05"), Some(12), &none, today).is_empty());
        let all: BTreeSet<i64> = (1..=12).collect();
        assert!(missing_episodes(air, Some(12), &all, d("2027-01-01")).is_empty());
        // 集数未知：按推算继续
        assert_eq!(missing_episodes(air, None, &have, today), vec![2]);
        // 总集数封顶
        assert_eq!(missing_episodes(air, Some(2), &none, d("2026-11-30")), Vec::<i64>::new());
    }
}
