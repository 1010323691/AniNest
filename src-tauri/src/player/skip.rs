//! 片头片尾时间：媒体库文件 → Bangumi 条目 → MAL ID（bangumi-data）→ AniSkip，结果按片源时长缓存。见 ADR 0007。

use chrono::{Days, NaiveDate, Utc};
use sqlx::SqlitePool;

use crate::core::AppResult;
use crate::core::state::AppState;
use crate::library::service::Library;
use crate::providers::aniskip::{self, SkipTimes};

/// 查到的结果缓存 30 天
const FOUND_TTL: i64 = 30 * 24 * 3600;
/// 查不到时：播出两周内的集（社区多在播出后几天补录）1 天后重查，更早的 14 天后重查
const RECENT_MISS_TTL: i64 = 24 * 3600;
const OLD_MISS_TTL: i64 = 14 * 24 * 3600;
const RECENT_EPISODE_DAYS: i64 = 14;
/// 太短的视频（预告、片段）不查
const MIN_DURATION: f64 = 300.0;

/// 一个媒体库文件的片头片尾；查不到、对不上或请求失败时为空
pub async fn skip_times(state: &AppState, media_id: i64, duration: f64) -> AppResult<SkipTimes> {
    if !duration.is_finite() || duration < MIN_DURATION {
        return Ok(SkipTimes::default());
    }
    let file = Library { db: &state.db }.file(media_id).await?;
    let (Some(anime_id), Some(episode)) = (file.anime_id, file.episode.and_then(|e| u32::try_from(e).ok()).filter(|e| *e > 0)) else {
        return Ok(SkipTimes::default());
    };
    let Some((air_date, eps)) = sqlx::query_as::<_, (Option<String>, Option<i64>)>("SELECT air_date, eps FROM anime WHERE id = ?")
        .bind(anime_id)
        .fetch_optional(&state.db)
        .await?
    else {
        return Ok(SkipTimes::default());
    };
    // 集号超出这个条目的集数：多半是按系列总集数编的文件，对不上 MAL 的集号，不查
    if eps.is_some_and(|n| n > 0 && i64::from(episode) > n) {
        return Ok(SkipTimes::default());
    }
    let Some(mal_id) = state.bangumi.data.mal_id(anime_id, air_date.as_deref()).await else {
        return Ok(SkipTimes::default());
    };
    let mal_ep = mal_episode(state, anime_id, mal_id, episode).await?;
    let length = duration.round() as u32;
    let now = Utc::now().timestamp();
    let miss_ttl = if recently_aired(air_date.as_deref(), episode, now) {
        RECENT_MISS_TTL
    } else {
        OLD_MISS_TTL
    };
    let body = cached_or_fetch(&state.db, now, miss_ttl, mal_id, mal_ep, length, || {
        aniskip::fetch(&state.http, mal_id, mal_ep, length)
    })
    .await?;
    Ok(body.map(|b| aniskip::parse(&b, duration)).unwrap_or_default())
}

/// 这一集在 MAL 条目里的集号。分割放送的后几部分在 Bangumi 是单独的条目，MAL 多数也分开；
/// MAL 把几部分合成一个条目（与这一季第一部分是同一个 MAL ID）时，集号要接着前几部分往下数
async fn mal_episode(state: &AppState, anime_id: i64, mal_id: u64, episode: u32) -> AppResult<u32> {
    let head: Option<(i64, Option<String>, i64)> = sqlx::query_as(
        "SELECT h.anime_id, a.air_date, s.episode_offset FROM anime_series s
         JOIN anime_series h ON h.root_id = s.root_id AND h.season = s.season AND h.episode_offset = 0 AND h.anime_id <> s.anime_id
         JOIN anime a ON a.id = h.anime_id
         WHERE s.anime_id = ? AND s.season > 0 AND s.episode_offset > 0 ORDER BY h.anime_id LIMIT 1",
    )
    .bind(anime_id)
    .fetch_optional(&state.db)
    .await?;
    let Some((head_id, head_air, offset)) = head else { return Ok(episode) };
    let shared = state.bangumi.data.mal_id(head_id, head_air.as_deref()).await == Some(mal_id);
    Ok(shift_episode(episode, offset, shared))
}

fn shift_episode(episode: u32, offset: i64, shared_mal: bool) -> u32 {
    match u32::try_from(offset) {
        Ok(offset) if shared_mal => episode.saturating_add(offset),
        _ => episode,
    }
}

/// 按开播日与每周一集推算这一集是否在两周内播出；没有开播日时按较早处理
fn recently_aired(air_date: Option<&str>, episode: u32, now: i64) -> bool {
    let Some(first) = air_date.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) else {
        return false;
    };
    let Some(aired) = first.checked_add_days(Days::new(7 * u64::from(episode - 1))) else {
        return false;
    };
    let aired = aired.and_hms_opt(0, 0, 0).map(|t| t.and_utc().timestamp()).unwrap_or(i64::MAX);
    now - aired <= RECENT_EPISODE_DAYS * 24 * 3600
}

/// 读缓存，过期或没有时请求；请求失败时用旧缓存（没有就当查不到，不写缓存）
async fn cached_or_fetch<F, Fut>(db: &SqlitePool, now: i64, miss_ttl: i64, mal_id: u64, episode: u32, length: u32, fetch: F) -> AppResult<Option<String>>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = AppResult<Option<String>>>,
{
    let mal = mal_id as i64;
    let row: Option<(Option<String>, i64)> = sqlx::query_as("SELECT body, fetched_at FROM skip_time WHERE mal_id = ? AND episode = ? AND length_sec = ?")
        .bind(mal)
        .bind(episode)
        .bind(length)
        .fetch_optional(db)
        .await?;
    if let Some((body, at)) = &row {
        let ttl = if body.is_some() { FOUND_TTL } else { miss_ttl };
        if now - at < ttl {
            return Ok(body.clone());
        }
    }
    match fetch().await {
        Ok(body) => {
            sqlx::query(
                "INSERT INTO skip_time (mal_id, episode, length_sec, body, fetched_at) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(mal_id, episode, length_sec) DO UPDATE SET body = excluded.body, fetched_at = excluded.fetched_at",
            )
            .bind(mal)
            .bind(episode)
            .bind(length)
            .bind(&body)
            .bind(now)
            .execute(db)
            .await?;
            Ok(body)
        }
        Err(e) => {
            tracing::debug!(mal_id, episode, error = %e, "查询片头片尾失败");
            Ok(row.and_then(|(body, _)| body))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipKind {
    Op,
    Ed,
}

/// 播放器里该做的事
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SkipAction {
    /// 刚进入区间：提示可以跳过（按键跳到 `.1`）
    Hint(SkipKind),
    /// 自动跳过：跳到区间终点
    Skip(SkipKind, f64),
}

/// 一个文件播放期间的跳过状态：每个区间只自动跳一次，往回拖进去想看时只提示不再跳
#[derive(Debug, Default)]
pub struct Skipper {
    times: SkipTimes,
    region: Option<SkipKind>,
    auto_done: Vec<SkipKind>,
}

impl Skipper {
    pub fn new(times: SkipTimes) -> Self {
        Self { times, ..Self::default() }
    }

    fn range(&self, kind: SkipKind) -> Option<(f64, f64)> {
        match kind {
            SkipKind::Op => self.times.op,
            SkipKind::Ed => self.times.ed,
        }
    }

    /// 播放位置更新；离终点不到 1 秒的不算在区间里（跳过后不会再次命中）
    pub fn on_time(&mut self, t: f64, auto: bool) -> Option<SkipAction> {
        let at = [SkipKind::Op, SkipKind::Ed]
            .into_iter()
            .find(|k| self.range(*k).is_some_and(|(s, e)| t >= s && t < e - 1.0));
        if at == self.region {
            return None;
        }
        self.region = at;
        let kind = at?;
        if auto && !self.auto_done.contains(&kind) {
            self.auto_done.push(kind);
            self.region = None;
            return self.range(kind).map(|(_, e)| SkipAction::Skip(kind, e));
        }
        Some(SkipAction::Hint(kind))
    }

    /// 用户按了跳过：当前在区间里时返回终点
    pub fn skip_now(&mut self) -> Option<(SkipKind, f64)> {
        let kind = self.region.take()?;
        self.range(kind).map(|(_, e)| (kind, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::AppError;

    #[test]
    fn skipper_hints_skips_once_and_respects_rewinds() {
        let times = SkipTimes {
            op: Some((10.0, 100.0)),
            ed: Some((1300.0, 1390.0)),
        };
        // 不自动跳：进入区间时提示一次，按键跳到终点
        let mut s = Skipper::new(times);
        assert_eq!(s.on_time(5.0, false), None);
        assert_eq!(s.on_time(12.0, false), Some(SkipAction::Hint(SkipKind::Op)));
        assert_eq!(s.on_time(20.0, false), None, "同一区间只提示一次");
        assert_eq!(s.skip_now(), Some((SkipKind::Op, 100.0)));
        assert_eq!(s.skip_now(), None);
        assert_eq!(s.on_time(99.5, false), None, "终点前 1 秒内不算");
        // 自动跳：第一次进入直接跳；往回拖进片头只提示
        let mut s = Skipper::new(times);
        assert_eq!(s.on_time(10.0, true), Some(SkipAction::Skip(SkipKind::Op, 100.0)));
        assert_eq!(s.on_time(100.0, true), None);
        assert_eq!(s.on_time(50.0, true), Some(SkipAction::Hint(SkipKind::Op)));
        assert_eq!(s.on_time(1310.0, true), Some(SkipAction::Skip(SkipKind::Ed, 1390.0)));
        // 没有数据：什么都不做
        assert_eq!(Skipper::default().on_time(50.0, true), None);
    }

    #[test]
    fn split_cour_episodes_continue_only_on_a_shared_mal_entry() {
        assert_eq!(shift_episode(1, 13, true), 14, "MAL 合成一个条目：接着前一部分数");
        assert_eq!(shift_episode(1, 13, false), 1, "MAL 也分开：用本条目的集号");
        assert_eq!(shift_episode(3, 0, true), 3);
    }

    #[test]
    fn recent_episodes_are_rechecked_sooner() {
        let now = NaiveDate::from_ymd_opt(2026, 10, 30)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp();
        assert!(recently_aired(Some("2026-10-03"), 4, now), "第 4 集 10-24 播出");
        assert!(!recently_aired(Some("2026-10-03"), 1, now), "第 1 集已播出四周");
        assert!(!recently_aired(None, 4, now));
    }

    #[tokio::test]
    async fn caches_hits_and_misses_and_falls_back_on_errors() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = crate::database::connect(&tmp.path().join("t.db")).await.expect("db");
        let hit = || async { Ok(Some("body".to_owned())) };
        let fail = || async { Err(AppError::Network("down".into())) };
        let never = || -> std::future::Ready<AppResult<Option<String>>> { panic!("不应请求") };
        // 请求失败且没有缓存：当查不到，不写缓存
        assert_eq!(cached_or_fetch(&db, 0, 10, 1, 1, 1420, fail).await.expect("fail"), None);
        assert_eq!(cached_or_fetch(&db, 0, 10, 1, 1, 1420, hit).await.expect("hit").as_deref(), Some("body"));
        // 有效期内直接用缓存
        assert_eq!(cached_or_fetch(&db, 100, 10, 1, 1, 1420, never).await.expect("cached").as_deref(), Some("body"));
        // 过期后请求失败：用旧缓存
        assert_eq!(
            cached_or_fetch(&db, FOUND_TTL + 1, 10, 1, 1, 1420, fail).await.expect("stale").as_deref(),
            Some("body")
        );
        // 查不到也缓存，按 miss_ttl 过期
        let miss = || async { Ok(None) };
        assert_eq!(cached_or_fetch(&db, 0, 10, 1, 2, 1420, miss).await.expect("miss"), None);
        assert_eq!(cached_or_fetch(&db, 5, 10, 1, 2, 1420, never).await.expect("miss cached"), None);
        assert_eq!(cached_or_fetch(&db, 11, 10, 1, 2, 1420, hit).await.expect("recheck").as_deref(), Some("body"));
    }
}
