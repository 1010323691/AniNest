//! 弹幕（ADR 0011、0012）：远端弹幕来自 AniNest 云服务（服务端代拉弹弹play开放弹幕网络并缓存），
//! 自部署配置了弹弹play凭据时也可直连；用户自己发的弹幕只存本地，与远端合并给播放页。
//!
//! - 按 Bangumi 条目 ID 找弹弹play番剧，再按集号找剧集；只映射正片（`ep:*`）
//! - 远端来源依次为：云服务（要登录 AniNest 账号）→ 自部署凭据直连 → 无
//! - 远端失败、未配置或找不到对应剧集时，照常返回本地弹幕

pub mod ass;
pub mod dandanplay;
pub mod store;

use chrono::{NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::library::progress::{EpisodeKey, EpisodeKind};

/// 本地弹幕最长字数
const MAX_TEXT_CHARS: usize = 100;
const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
/// 云服务的弹幕本机缓存半小时（ADR 0012）：弹幕一集只在打开时取一次，播放页对同一集本就缓存 10 分钟，
/// 再短只会在短时间内重开同一集时多发请求；自己发弹幕后会立即作废这份缓存，刚发的照样看得到。
/// 云服务不可达时用本机旧副本
const CLOUD_TTL: i64 = 30 * 60;

/// 弹幕来源：播放页据此给平台用户的弹幕加标识
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// 弹弹play开放弹幕网络
    Dandan,
    /// AniNest 平台用户（云服务）
    Aninest,
    /// 本机发送、只存本地
    #[default]
    Local,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    /// 出现时间（秒）
    pub time: f64,
    /// 1 滚动、4 底部、5 顶部
    pub mode: u8,
    /// 0xRRGGBB
    pub color: u32,
    pub text: String,
    #[serde(default)]
    pub source: Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    /// 没有可用的远端来源（未配置云服务或没登录，也没有弹弹play凭据）
    Unconfigured,
    /// 弹弹play没有对应的番剧或剧集
    Unmatched,
    /// 请求失败且没有缓存
    Failed,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Danmaku {
    pub status: Status,
    /// 按出现时间排序，远端与本地混合
    pub comments: Vec<Comment>,
}

pub(crate) enum Remote {
    Comments(Vec<Comment>),
    Unconfigured,
    Unmatched,
}

pub async fn get(host: &Host, anime_id: i64, key: &EpisodeKey) -> AppResult<Danmaku> {
    let mut comments = store::list_local(&host.db, anime_id, &key.to_string()).await?;
    let status = match remote(host, crate::cloud::base_url(), anime_id, key).await {
        Ok(Remote::Comments(mut list)) => {
            comments.append(&mut list);
            Status::Ok
        }
        Ok(Remote::Unconfigured) => Status::Unconfigured,
        Ok(Remote::Unmatched) => Status::Unmatched,
        Err(e) => {
            tracing::warn!(anime_id, episode = %key, error = %e, "获取弹幕失败");
            Status::Failed
        }
    };
    comments.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(Danmaku { status, comments })
}

pub(crate) async fn remote(host: &Host, cloud: Option<String>, anime_id: i64, key: &EpisodeKey) -> AppResult<Remote> {
    // 云端弹幕只给登录用户看：没登录时跳过云服务，之前登录时缓存的副本也不用
    let cloud = match cloud {
        Some(base) if crate::cloud::signed_in(host, &base).await => Some(base),
        _ => None,
    };
    if cloud.is_none() && dandanplay::credentials().is_none() {
        return Ok(Remote::Unconfigured);
    }
    let mut cloud_error = None;
    if let Some(base) = cloud {
        // 服务端已按弹弹play口径缓存，本机只短暂缓存；云服务不可达时用本机旧副本
        let body = store::cached(
            &host.db,
            &cloud_cache_key(anime_id, key),
            |_, age| age < CLOUD_TTL,
            || async {
                let sort = absolute_sort(host, anime_id, key.as_number()).await;
                crate::cloud::fetch_danmaku(host, &base, anime_id, key, sort).await
            },
        )
        .await;
        // 取的时候才发现登录已失效（或期间退出了）：账号已清掉，退回的本机旧副本同样不能用
        if !crate::cloud::signed_in(host, &base).await {
            if dandanplay::credentials().is_none() {
                return Ok(Remote::Unconfigured);
            }
        } else {
            match body.and_then(|b| crate::cloud::parse_danmaku(&b)) {
                Ok(crate::cloud::CloudDanmaku::Comments(list)) => return Ok(Remote::Comments(list)),
                Ok(crate::cloud::CloudDanmaku::Unmatched) => return Ok(Remote::Unmatched),
                Ok(crate::cloud::CloudDanmaku::Unavailable) => {}
                Err(e) => {
                    tracing::warn!(anime_id, episode = %key, error = %e, "云服务取弹幕失败");
                    cloud_error = Some(e);
                }
            }
        }
    }
    // 云服务不可用时，自部署配置了弹弹play凭据就直连；否则报告失败（界面照常显示本地弹幕）
    let Some(cred) = dandanplay::credentials() else {
        return Err(cloud_error.unwrap_or_else(|| AppError::Network("没有可用的弹幕来源".into())));
    };
    // 直连只映射正片；云服务对特别篇也会返回平台用户弹幕，所以这一步放在云服务之后
    if key.kind != EpisodeKind::Ep {
        return Ok(Remote::Unmatched);
    }
    direct(host, anime_id, key, cred).await
}

/// 自部署凭据直连弹弹play（签名模式），带本机缓存
async fn direct(host: &Host, anime_id: i64, key: &EpisodeKey, cred: dandanplay::Credentials) -> AppResult<Remote> {
    let client = dandanplay::Client::new(&host.http, cred);
    // 有对应条目时映射缓存 7 天；没有时 1 天后再问（弹弹play会陆续补上新番）
    let detail = store::cached(
        &host.db,
        &format!("map:{anime_id}"),
        |body, age| age < if dandanplay::has_bangumi(body) { 7 * DAY } else { DAY },
        || client.bangumi_by_bgmtv(anime_id),
    )
    .await?;
    let episodes = dandanplay::parse_episodes(&detail)?;
    if episodes.is_empty() {
        return Ok(Remote::Unmatched);
    }
    let number = key.as_number();
    let mut found = dandanplay::pick_episode(&episodes, &[number]);
    if found.is_none() {
        // 续作在弹弹play可能沿用总集数编号：改用 Bangumi 章节的绝对序号再找一次
        if let Some(sort) = absolute_sort(host, anime_id, number).await {
            found = dandanplay::pick_episode(&episodes, &[sort]);
        }
    }
    let Some(episode) = found else {
        return Ok(Remote::Unmatched);
    };
    let ttl = comment_ttl(episode.air_date.as_deref(), Utc::now().date_naive());
    let body = store::cached(
        &host.db,
        &format!("ep:{}", episode.episode_id),
        |_, age| age < ttl,
        || client.comments(episode.episode_id),
    )
    .await?;
    Ok(Remote::Comments(dandanplay::parse_comments(&body)?))
}

/// 季内集号对应的 Bangumi 绝对序号（与季内集号相同时没有意义，返回 None）
async fn absolute_sort(host: &Host, anime_id: i64, number: f64) -> Option<f64> {
    let episodes = host.bangumi.episodes(anime_id).await.ok()?;
    episodes
        .iter()
        .find(|e| e.ep.unwrap_or(e.sort) == number)
        .map(|e| e.sort)
        .filter(|sort| *sort != number)
}

/// 弹幕缓存时长：刚播出的变化快，老番几乎不变
fn comment_ttl(air_date: Option<&str>, today: NaiveDate) -> i64 {
    let Some(date) = air_date.and_then(|d| d.get(..10)).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) else {
        return 4 * HOUR;
    };
    match (today - date).num_days() {
        ..=2 => HOUR,
        3..=30 => 4 * HOUR,
        _ => 3 * DAY,
    }
}

/// 检查并规范一条用户要发的弹幕
pub fn normalize(time: f64, mode: u8, color: u32, text: &str) -> AppResult<Comment> {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let text = text.trim();
    if text.is_empty() {
        return Err(AppError::validation("text", "弹幕内容不能为空"));
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(AppError::validation("text", format!("弹幕最多 {MAX_TEXT_CHARS} 个字")));
    }
    if !time.is_finite() || !(0.0..=DAY as f64).contains(&time) {
        return Err(AppError::validation("time", "弹幕时间无效"));
    }
    if !matches!(mode, 1 | 4 | 5) {
        return Err(AppError::validation("mode", "弹幕类型无效"));
    }
    if color > 0xFF_FF_FF {
        return Err(AppError::validation("color", "弹幕颜色无效"));
    }
    Ok(Comment {
        time: (time * 100.0).round() / 100.0,
        mode,
        color,
        text: text.to_owned(),
        source: Source::Local,
    })
}

pub async fn send(host: &Host, anime_id: i64, key: &EpisodeKey, comment: Comment) -> AppResult<Comment> {
    if anime_id <= 0 {
        return Err(AppError::validation("animeId", "番剧标识无效"));
    }
    // 接入云服务且提供账号的版本：以登录账号发平台弹幕（所有人可见）。未登录、被封禁、太频繁等由界面提示；
    // 云服务不可达时退回只存本机，发弹幕本身照常可用。服务端版与没有云服务的自部署照旧只存本机
    if crate::cloud::accounts_supported()
        && let Some(base) = crate::cloud::base_url()
    {
        match crate::cloud::send_danmaku(host, &base, anime_id, key, &comment).await {
            Ok(sent) => {
                // 下次打开这一集直接向云服务重取，能看到刚发的
                store::expire(&host.db, &cloud_cache_key(anime_id, key)).await;
                return Ok(sent);
            }
            Err(e @ AppError::Validation { .. }) => return Err(e),
            Err(e) => tracing::warn!(anime_id, episode = %key, error = %e, "云服务发弹幕失败，只存本机"),
        }
    }
    store::add_local(&host.db, anime_id, &key.to_string(), &comment).await?;
    Ok(comment)
}

fn cloud_cache_key(anime_id: i64, key: &EpisodeKey) -> String {
    format!("cloud:{anime_id}:{key}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ttl_follows_air_date() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
        assert_eq!(comment_ttl(Some("2026-12-18T23:30:00"), today), HOUR);
        assert_eq!(comment_ttl(Some("2026-12-25T00:00:00"), today), HOUR, "还没播出的也短缓存");
        assert_eq!(comment_ttl(Some("2026-12-01T23:30:00"), today), 4 * HOUR);
        assert_eq!(comment_ttl(Some("2020-04-01"), today), 3 * DAY);
        assert_eq!(comment_ttl(None, today), 4 * HOUR);
        assert_eq!(comment_ttl(Some("bad"), today), 4 * HOUR);
    }

    #[tokio::test]
    async fn guests_get_no_cloud_danmaku_even_if_cached() {
        let tmp = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(tmp.path()).await;
        let key = EpisodeKey::parse("ep:1").unwrap();
        store::cached(
            &host.db,
            &cloud_cache_key(7, &key),
            |_, _| true,
            || async { Ok(r#"{"status":"ok","comments":[{"time":1,"text":"hi","source":"dandan"}]}"#.to_owned()) },
        )
        .await
        .unwrap();
        let got = remote(&host, Some("http://127.0.0.1:9".into()), 7, &key).await.unwrap();
        assert!(matches!(got, Remote::Unconfigured), "没登录时不用之前缓存的云端弹幕");
    }

    #[test]
    fn normalizes_user_comments() {
        let c = normalize(12.345, 1, 0xFFFFFF, "  第一\n次  ").unwrap();
        assert_eq!(c.text, "第一 次");
        assert_eq!(c.time, 12.35);
        assert!(normalize(1.0, 1, 0, "   ").is_err());
        assert!(normalize(1.0, 1, 0, &"字".repeat(101)).is_err());
        assert!(normalize(1.0, 1, 0, &"字".repeat(100)).is_ok());
        assert!(normalize(f64::NAN, 1, 0, "x").is_err());
        assert!(normalize(-1.0, 1, 0, "x").is_err());
        assert!(normalize(1.0, 2, 0, "x").is_err());
        assert!(normalize(1.0, 1, 0x1000000, "x").is_err());
    }
}
