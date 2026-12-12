//! 在线测速与播放质量的短期缓存。数据库不可用时继续播放。
use crate::core::host::Host;

const TTL_SECS: i64 = 900;
const RETENTION_SECS: i64 = 30 * 86400;

#[derive(Clone, Default, Debug, sqlx::FromRow)]
pub struct Sample {
    pub rate: i64,
    pub first_ms: Option<u64>,
    pub ready: bool,
    pub margin: Option<f64>,
    pub age_secs: u64,
    pub waits: u32,
    pub wait_ms: u64,
    pub played_ms: u64,
}

pub async fn record(host: &Host, hash: &str, file: i32, anime_id: i64, key: &str, environment: &str, sample: Sample) {
    if hash.is_empty() || sample.age_secs > TTL_SECS as u64 {
        return;
    }
    let now = chrono::Utc::now().timestamp_micros();
    let measured = now - sample.age_secs as i64 * 1_000_000;
    let playback = sample.played_ms > 0 || sample.waits > 0 || sample.wait_ms > 0;
    let ms = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    let _ = sqlx::query(
        "INSERT INTO online_probe_history
         (info_hash, anime_id, episode_key, environment, file_index, measured_at, rate, first_ms, ready, margin, playback_at, waits, wait_ms, played_ms)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT DO UPDATE SET
            measured_at = excluded.measured_at, rate = excluded.rate, first_ms = excluded.first_ms,
            ready = excluded.ready, margin = excluded.margin,
            playback_at = COALESCE(excluded.playback_at, playback_at),
            waits = CASE WHEN excluded.playback_at IS NULL THEN waits ELSE excluded.waits END,
            wait_ms = CASE WHEN excluded.playback_at IS NULL THEN wait_ms ELSE excluded.wait_ms END,
            played_ms = CASE WHEN excluded.playback_at IS NULL THEN played_ms ELSE excluded.played_ms END
         WHERE excluded.measured_at >= measured_at",
    )
    .bind(hash)
    .bind(anime_id)
    .bind(key)
    .bind(environment)
    .bind(file)
    .bind(measured)
    .bind(sample.rate)
    .bind(sample.first_ms.map(ms))
    .bind(sample.ready)
    .bind(sample.margin)
    .bind(playback.then_some(measured))
    .bind(sample.waits)
    .bind(ms(sample.wait_ms))
    .bind(ms(sample.played_ms))
    .execute(&host.db)
    .await;
    let _ = sqlx::query("DELETE FROM online_probe_history WHERE measured_at < ?")
        .bind(now - RETENTION_SECS * 1_000_000)
        .execute(&host.db)
        .await;
}

pub async fn recent(host: &Host, hash: &str, anime_id: i64, key: &str, environment: &str) -> Option<Sample> {
    recent_file(host, hash, None, anime_id, key, environment).await
}

/// 选源前按集取最近记录；播放文件确定后只读取同一文件的测速。
pub async fn recent_file(host: &Host, hash: &str, file: Option<i32>, anime_id: i64, key: &str, environment: &str) -> Option<Sample> {
    let now = chrono::Utc::now().timestamp_micros();
    sqlx::query_as(
        "SELECT rate, first_ms, ready, margin, (?1 - measured_at) / 1000000 AS age_secs,
            CASE WHEN playback_at >= ?2 THEN waits ELSE 0 END AS waits,
            CASE WHEN playback_at >= ?2 THEN wait_ms ELSE 0 END AS wait_ms,
            CASE WHEN playback_at >= ?2 THEN played_ms ELSE 0 END AS played_ms
         FROM online_probe_history
         WHERE measured_at BETWEEN ?2 AND ?1 AND info_hash = ?3 AND anime_id = ?4 AND episode_key = ?5 AND environment = ?6
           AND (?7 IS NULL OR file_index = ?7)
         ORDER BY measured_at DESC LIMIT 1",
    )
    .bind(now)
    .bind(now - TTL_SECS * 1_000_000)
    .bind(hash)
    .bind(anime_id)
    .bind(key)
    .bind(environment)
    .bind(file)
    .fetch_optional(&host.db)
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn probes_preserve_same_file_playback_without_extending_its_lifetime() {
        let tmp = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(tmp.path()).await;
        let playback = Sample {
            waits: 2,
            wait_ms: 700,
            played_ms: 45000,
            age_secs: 20,
            ..Sample::default()
        };
        record(&host, "ABC", 1, 3, "ep:1", "web", playback).await;
        let probe = Sample {
            rate: 12345,
            first_ms: Some(100),
            ready: true,
            margin: Some(3.1),
            age_secs: 10,
            ..Sample::default()
        };
        record(&host, "abc", 1, 3, "ep:1", "web", probe).await;
        let read = || recent(&host, "abc", 3, "ep:1", "web");
        let sample = read().await.unwrap();
        assert_eq!((sample.waits, sample.wait_ms, sample.played_ms), (2, 700, 45000));
        assert_eq!((sample.rate, sample.first_ms, sample.ready, sample.margin), (12345, Some(100), true, Some(3.1)));
        assert!(sample.age_secs >= 10);
        assert!(recent(&host, "abc", 3, "ep:2", "web").await.is_none());
        assert!(recent(&host, "abc", 3, "ep:1", "mpv").await.is_none());
        sqlx::query("UPDATE online_probe_history SET playback_at = 0").execute(&host.db).await.unwrap();
        assert_eq!(read().await.unwrap().played_ms, 0);
        record(&host, "abc", 2, 3, "ep:1", "web", Sample::default()).await;
        assert_eq!(read().await.unwrap().rate, 0);
        let old_file = recent_file(&host, "abc", Some(1), 3, "ep:1", "web").await.unwrap();
        assert_eq!(old_file.rate, 12345);
        assert!(recent_file(&host, "abc", Some(3), 3, "ep:1", "web").await.is_none());
        sqlx::query("UPDATE online_probe_history SET measured_at = measured_at - 86400000000 * file_index * 20")
            .execute(&host.db)
            .await
            .unwrap();
        record(&host, "other", 1, 3, "ep:1", "web", Sample::default()).await;
        let retained: Vec<i32> = sqlx::query_scalar("SELECT file_index FROM online_probe_history WHERE info_hash = 'abc'")
            .fetch_all(&host.db)
            .await
            .unwrap();
        assert_eq!(retained, [1]);
        assert!(read().await.is_none());
    }
}
