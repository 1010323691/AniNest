//! AniList（<https://anilist.co>）：只取番剧的横幅图（bannerImage，约 1900×400），给手机发现页的头图轮播用。
//!
//! Bangumi 只有竖版封面。按 bangumi-data 里的 MAL ID 精确对应 AniList 条目，不按标题猜；
//! 没有 MAL ID、AniList 没有横幅或请求失败时，头图照旧用封面。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::http::Http;
use crate::core::{AppError, AppResult};

const API: &str = "https://graphql.anilist.co";
/// 横幅图很少更换；新番开播后才补上横幅的情况，3 天内会重新查到
const TTL: Duration = Duration::from_secs(3 * 24 * 3600);
/// 一次最多查这么多部（头图 5 部，没有横幅的由前端用封面合成）
pub const MAX_IDS: usize = 10;
const QUERY: &str = "query($ids:[Int]){Page(perPage:10){media(idMal_in:$ids,type:ANIME){idMal bannerImage}}}";

/// 只接受 AniList 自己图床上的 https 地址
fn valid(url: &str) -> bool {
    url::Url::parse(url)
        .is_ok_and(|u| u.scheme() == "https" && u.username().is_empty() && u.host_str().is_some_and(|h| h == "anilist.co" || h.ends_with(".anilist.co")))
}

/// 响应里各 MAL ID 的横幅图；没有横幅或地址不合规的不收
fn parse(body: &str) -> HashMap<u64, String> {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return HashMap::new() };
    let Some(list) = v.pointer("/data/Page/media").and_then(Value::as_array) else {
        return HashMap::new();
    };
    list.iter()
        .filter_map(|m| {
            let id = m.get("idMal")?.as_u64()?;
            let url = m.get("bannerImage")?.as_str().filter(|u| valid(u))?;
            Some((id, url.to_owned()))
        })
        .collect()
}

/// 一次请求最多等这么久：连不上时头图早已显示封面，不必按通用重试策略等上一分多钟
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
/// 请求失败后这段时间内不再访问 AniList（有旧缓存用旧缓存，没有就不显示横幅）
const COOLDOWN: Duration = Duration::from_secs(30 * 60);
static LAST_FAILURE: Mutex<Option<Instant>> = Mutex::new(None);

fn cooling_down(last: &Mutex<Option<Instant>>) -> bool {
    last.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|at| at.elapsed() < COOLDOWN)
}

fn record(last: &Mutex<Option<Instant>>, ok: bool) {
    *last.lock().unwrap_or_else(|e| e.into_inner()) = if ok { None } else { Some(Instant::now()) };
}

/// 只发一次、限时的请求，不重试
async fn fetch(http: &Http, api: &str, body: &Value) -> AppResult<String> {
    match tokio::time::timeout(REQUEST_TIMEOUT, http.try_post_json_text(api, body)).await {
        Ok(Ok(text)) => Ok(text),
        Ok(Err(f)) => Err(f.error),
        Err(_) => Err(AppError::Network("AniList 请求超时".into())),
    }
}

/// 按 MAL ID 取横幅图地址；没有的不出现在结果里。候选合成一次请求，按这组 ID 缓存。
/// AniList 连不上且没有缓存时为 None（调用方据此不顺延、直接用封面）；有旧缓存时用旧缓存
pub async fn banners(http: &Http, mal_ids: &[u64]) -> Option<HashMap<u64, String>> {
    lookup(http, API, &LAST_FAILURE, mal_ids).await
}

async fn lookup(http: &Http, api: &str, last: &Mutex<Option<Instant>>, mal_ids: &[u64]) -> Option<HashMap<u64, String>> {
    let mut ids: Vec<u64> = mal_ids.iter().copied().filter(|id| *id > 0).take(MAX_IDS).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Some(HashMap::new());
    }
    let key = format!("anilist:banners:{}", ids.iter().map(u64::to_string).collect::<Vec<_>>().join(","));
    if cooling_down(last) {
        return http.cached_row(&key).await.map(|(body, _)| parse(&body));
    }
    let body = json!({ "query": QUERY, "variables": { "ids": ids } });
    let result = http.cached_entry(&key, TTL, false, || fetch(http, api, &body)).await;
    // 请求失败时 cached_entry 会退回过期的旧副本：拿到的不是新鲜结果就算这次失败
    record(
        last,
        result.as_ref().is_ok_and(|(_, at)| chrono::Utc::now().timestamp() - at < TTL.as_secs() as i64),
    );
    match result {
        Ok((text, _)) => Some(parse(&text)),
        Err(e) => {
            tracing::debug!(error = %e, "AniList 横幅获取失败，头图使用封面");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_https_anilist_banners() {
        let body = r#"{"data":{"Page":{"media":[
            {"idMal":1,"bannerImage":"https://s4.anilist.co/file/anilistcdn/media/anime/banner/1.jpg"},
            {"idMal":2,"bannerImage":null},
            {"idMal":3,"bannerImage":"http://s4.anilist.co/a.jpg"},
            {"idMal":4,"bannerImage":"https://evil.example/anilist.co/a.jpg"},
            {"idMal":5,"bannerImage":"https://anilist.co.evil.example/a.jpg"},
            {"idMal":6,"bannerImage":"https://evil.example#.anilist.co/a.jpg"},
            {"idMal":7,"bannerImage":"https://evil.example?.anilist.co/a.jpg"},
            {"idMal":8,"bannerImage":"https://x@evil.example\\.anilist.co/a.jpg"},
            {"bannerImage":"https://s4.anilist.co/no-id.jpg"}
        ]}}}"#;
        let got = parse(body);
        assert_eq!(got.len(), 1);
        assert_eq!(got[&1], "https://s4.anilist.co/file/anilistcdn/media/anime/banner/1.jpg");
        assert!(parse("<html>").is_empty());
        assert!(parse(r#"{"errors":[{"status":429}]}"#).is_empty());
    }

    /// 本机端口：接受连接后立即断开，记下连接次数
    async fn dead_api() -> (String, std::sync::Arc<std::sync::atomic::AtomicU32>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let count = hits.clone();
        tokio::spawn(async move {
            while let Ok((conn, _)) = listener.accept().await {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                drop(conn);
            }
        });
        (url, hits)
    }

    async fn test_http(dir: &tempfile::TempDir) -> (Http, sqlx::SqlitePool) {
        let db = crate::database::connect(&dir.path().join("t.db")).await.unwrap();
        (Http::new(&Default::default(), db.clone()).unwrap(), db)
    }

    #[tokio::test]
    async fn unreachable_anilist_yields_no_banners_and_backs_off() {
        let tmp = tempfile::tempdir().unwrap();
        let (http, _) = test_http(&tmp).await;
        let (api, hits) = dead_api().await;
        let last = Mutex::new(None);
        let started = Instant::now();
        assert!(lookup(&http, &api, &last, &[1, 2]).await.is_none(), "连不上且没有缓存：不可用");
        assert!(started.elapsed() < REQUEST_TIMEOUT, "失败时不重试、不久等");
        let after_first = hits.load(std::sync::atomic::Ordering::SeqCst);
        assert!(after_first >= 1);
        assert!(lookup(&http, &api, &last, &[1, 2]).await.is_none(), "连不上且没有缓存：不可用");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), after_first, "冷却期内不再请求");
    }

    #[tokio::test]
    async fn unreachable_anilist_falls_back_to_stale_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let (http, db) = test_http(&tmp).await;
        let body = r#"{"data":{"Page":{"media":[{"idMal":1,"bannerImage":"https://s4.anilist.co/b/1.jpg"}]}}}"#;
        http.cached_entry("anilist:banners:1,2", TTL, false, || async { Ok(body.to_owned()) })
            .await
            .unwrap();
        sqlx::query("UPDATE http_cache SET fetched_at = 0").execute(&db).await.unwrap();
        let (api, _) = dead_api().await;
        let last = Mutex::new(None);
        assert_eq!(
            lookup(&http, &api, &last, &[2, 1]).await.expect("有旧缓存时可用").get(&1).map(String::as_str),
            Some("https://s4.anilist.co/b/1.jpg")
        );
        // 冷却期内也用旧副本
        assert_eq!(lookup(&http, &api, &last, &[1, 2]).await.map(|m| m.len()), Some(1));
    }
}
