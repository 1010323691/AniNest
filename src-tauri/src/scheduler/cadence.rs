//! 订阅的检查节奏：还没开播、已经完结且各集都选好版本的订阅不必按设定间隔反复检查；
//! 知道每周放送时刻的在播番，播出后几小时内（字幕组发布新集的时段）更勤地检查，其余时间放缓。
//! 只决定「这一轮要不要检查」，手动刷新与启动后的第一轮总是检查全部订阅。

use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};

/// 还没开播（距开播超过一天）的订阅的检查间隔
const UNAIRED: Duration = Duration::from_secs(6 * 3600);
/// 已完结且各集都已选好版本的订阅：只为修正版、更好的版本偶尔看看
const FINISHED: Duration = Duration::from_secs(12 * 3600);
/// 播出后这段时间内按设定间隔的一半检查（新集多在这时发布）
const HOT_WINDOW_SECS: i64 = 6 * 3600;
/// 播出后这段时间内按设定间隔检查（较慢的字幕组、修正版）
const WARM_WINDOW_SECS: i64 = 36 * 3600;
/// 其余时间的检查间隔（不短于设定间隔）
const QUIET: Duration = Duration::from_secs(3 * 3600);
/// 热窗口内的最短间隔
const HOT_MIN: Duration = Duration::from_secs(10 * 60);
const WEEK_SECS: i64 = 7 * 24 * 3600;

/// 判断检查节奏所需的订阅信息
#[derive(Debug, Clone, Default)]
pub struct PollInfo {
    pub id: i64,
    pub last_checked: Option<DateTime<Utc>>,
    pub air_date: Option<NaiveDate>,
    pub eps: Option<i64>,
    /// 本季已选好版本的集数（去重）
    pub selected: i64,
    /// 已知的完结时刻（Unix 秒）
    pub end: Option<i64>,
    /// 每周放送的周期起点（Unix 秒）
    pub weekly: Option<i64>,
}

impl PollInfo {
    fn unaired(&self, today: NaiveDate) -> bool {
        self.air_date.is_some_and(|d| d > today + chrono::Duration::days(1))
    }

    fn finished(&self, now: DateTime<Utc>) -> bool {
        let Some(eps) = self.eps.filter(|e| *e > 0) else { return false };
        let ended = match self.end {
            Some(end) => end <= now.timestamp(),
            // 没有完结时刻时按开播日 + 总集数周 + 一周缓冲推算（与订阅规则一致）
            None => self.air_date.is_some_and(|d| now.date_naive() > d + chrono::Duration::weeks(eps + 1)),
        };
        ended && self.selected >= eps
    }

    /// 这个订阅的检查间隔
    pub fn interval(&self, base: Duration, now: DateTime<Utc>) -> Duration {
        if self.unaired(now.date_naive()) {
            base.max(UNAIRED)
        } else if self.finished(now) {
            base.max(FINISHED)
        } else if let Some(anchor) = self.weekly.filter(|a| *a <= now.timestamp()) {
            // 距最近一次播出多久
            let since = (now.timestamp() - anchor).rem_euclid(WEEK_SECS);
            if since < HOT_WINDOW_SECS {
                (base / 2).max(HOT_MIN).min(base)
            } else if since < WARM_WINDOW_SECS {
                base
            } else {
                base.max(QUIET)
            }
        } else {
            base
        }
    }

    /// 这一轮是否到了该检查的时候；从没检查过的总是要检查
    pub fn due(&self, base: Duration, now: DateTime<Utc>) -> bool {
        let Some(last) = self.last_checked else { return true };
        let interval = chrono::Duration::from_std(self.interval(base, now)).unwrap_or(chrono::Duration::MAX);
        // 留一分钟余量：上一轮整批刷新耗时不同，避免刚好差几秒而多等一整轮
        now - last + chrono::Duration::minutes(1) >= interval
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn info(air: &str, eps: i64, selected: i64, last: &str) -> PollInfo {
        PollInfo {
            id: 1,
            last_checked: Some(at(last)),
            air_date: NaiveDate::parse_from_str(air, "%Y-%m-%d").ok(),
            eps: Some(eps),
            selected,
            end: None,
            weekly: None,
        }
    }

    #[test]
    fn unaired_and_finished_subscriptions_are_checked_less_often() {
        let base = Duration::from_secs(30 * 60);
        let now = at("2026-10-10T12:00:00Z");
        // 在播：按设定间隔
        let airing = info("2026-10-01", 12, 1, "2026-10-10T11:30:00Z");
        assert!(airing.due(base, now));
        assert!(!info("2026-10-01", 12, 1, "2026-10-10T11:45:00Z").due(base, now));
        // 下个月才开播：6 小时一次
        assert!(!info("2026-11-20", 12, 0, "2026-10-10T08:00:00Z").due(base, now));
        assert!(info("2026-11-20", 12, 0, "2026-10-10T05:30:00Z").due(base, now));
        // 明天开播：按设定间隔
        assert!(info("2026-10-11", 12, 0, "2026-10-10T11:30:00Z").due(base, now));
        // 早已完结、各集都选好：12 小时一次；还缺集的照常检查
        assert!(!info("2026-04-01", 12, 12, "2026-10-10T02:00:00Z").due(base, now));
        assert!(info("2026-04-01", 12, 12, "2026-10-09T23:30:00Z").due(base, now));
        assert!(info("2026-04-01", 12, 11, "2026-10-10T11:30:00Z").due(base, now));
        // 设定间隔比降频间隔还长时取设定值
        assert!(!info("2026-11-20", 12, 0, "2026-10-10T00:00:00Z").due(Duration::from_secs(24 * 3600), now));
        // 已知完结时刻优先于推算
        let mut ended = info("2026-10-01", 12, 12, "2026-10-10T02:00:00Z");
        assert!(ended.due(base, now), "按推算还在播");
        ended.end = Some(at("2026-10-09T15:00:00Z").timestamp());
        assert!(!ended.due(base, now));
        // 知道每周放送时刻：播出后 6 小时内间隔减半，36 小时后放缓到 3 小时
        let mut weekly = info("2026-10-01", 12, 1, "2026-10-10T11:50:00Z");
        weekly.weekly = Some(at("2026-10-03T10:00:00Z").timestamp());
        assert!(!weekly.due(base, now), "播出后 2 小时、10 分钟前查过");
        weekly.last_checked = Some(at("2026-10-10T11:44:00Z"));
        assert!(weekly.due(base, now), "热窗口内 15 分钟一次");
        weekly.weekly = Some(at("2026-10-08T12:00:00Z").timestamp());
        weekly.last_checked = Some(at("2026-10-10T10:00:00Z"));
        assert!(!weekly.due(base, now), "播出 2 天后 3 小时一次");
        weekly.last_checked = Some(at("2026-10-10T08:59:00Z"));
        assert!(weekly.due(base, now));
        // 从没检查过
        let mut never = airing.clone();
        never.last_checked = None;
        assert!(never.due(base, now));
    }
}
