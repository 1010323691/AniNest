//! 缺集提醒：与追番列表的「缺 N 集」同一口径（[`crate::commands::subscription::annotate`]）：
//! 追番中、总集数已知的订阅，起始集之后、未跳过、播出超过宽限期仍没有选到版本也不在媒体库里的集。
//! 每集只提醒一次（记在 `app_settings`），用户可在设置里关掉这类提醒。

use crate::core::AppResult;
use crate::core::host::Host;

const SEEN_KEY: &str = "notify.missingSeen";
const SEEN_CAP: usize = 1000;

/// 检查全部在追的番，发出缺集提醒
pub async fn check(host: &Host) -> AppResult<()> {
    if !host.settings.read().await.notification.events.episode_missing {
        return Ok(());
    }
    let subs = crate::commands::subscription::list_subscriptions(host).await?;
    if subs.iter().all(|v| v.missing_episodes.is_empty()) {
        return Ok(());
    }
    let mut seen = load_seen(host).await;
    let mut changed = false;
    for v in subs {
        let sub = v.subscription.id;
        let fresh: Vec<i64> = v
            .missing_episodes
            .iter()
            .copied()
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
            super::episode_missing(v.anime.display_name().to_owned(), fresh);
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
