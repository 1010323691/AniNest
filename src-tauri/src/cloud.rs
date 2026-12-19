//! AniNest 云服务（ADR 0012）：服务端闭源，客户端只用公开接口（`docs/dev/cloud-api.md`）。
//!
//! - 地址：运行时环境变量 `ANINEST_CLOUD_URL` 优先（设为空字符串即关闭），其次是构建时注入的同名变量；
//!   都没有时不使用云服务
//! - 首次用到时匿名登记本设备，令牌存在 `app_settings`（不随导出备份）；服务端不认令牌时重新登记一次
//! - 只发一次请求、不重试：云服务不可达时调用方立即降级，任何原有功能都不受影响

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::SqlitePool;

use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::danmaku::{Comment, Source};
use crate::library::progress::EpisodeKey;

const ENV: &str = "ANINEST_CLOUD_URL";
const DEVICE_KEY: &str = "cloud_device";
const REGISTER_TIMEOUT: Duration = Duration::from_secs(8);
/// 整集弹幕可能有几 MB
const DANMAKU_TIMEOUT: Duration = Duration::from_secs(15);

/// 同一时刻只登记一次设备
static REGISTERING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn normalize_base(raw: &str) -> Option<String> {
    let url = raw.trim().trim_end_matches('/');
    (url.starts_with("https://") || url.starts_with("http://")).then(|| url.to_owned())
}

/// 云服务地址；未配置或显式关闭时为 None
pub fn base_url() -> Option<String> {
    match std::env::var(ENV) {
        Ok(v) => normalize_base(&v),
        Err(_) => option_env!("ANINEST_CLOUD_URL").and_then(normalize_base),
    }
}

fn platform() -> String {
    let os = std::env::consts::OS;
    if cfg!(feature = "server") { format!("server-{os}") } else { os.to_owned() }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceRecord {
    base_url: String,
    token: String,
}

async fn stored_token(db: &SqlitePool, base: &str) -> Option<String> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM app_settings WHERE key = ?")
        .bind(DEVICE_KEY)
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
    let record: DeviceRecord = serde_json::from_str(&value?).ok()?;
    (record.base_url == base).then_some(record.token)
}

/// 本设备的令牌；`stale` 是服务端刚拒绝的旧令牌，此时重新登记
async fn device_token(host: &Host, base: &str, stale: Option<&str>) -> AppResult<String> {
    let _guard = REGISTERING.lock().await;
    if let Some(token) = stored_token(&host.db, base).await
        && Some(token.as_str()) != stale
    {
        return Ok(token);
    }
    let body = json!({ "platform": platform(), "appVersion": env!("CARGO_PKG_VERSION") });
    let (status, text) = host
        .http
        .send_once(|c| c.post(format!("{base}/v1/devices")).json(&body).timeout(REGISTER_TIMEOUT))
        .await?;
    if status != 200 {
        return Err(AppError::Network(format!("云服务登记设备失败（{status}）")));
    }
    #[derive(Deserialize)]
    struct Registered {
        token: String,
    }
    let registered: Registered = serde_json::from_str(&text).map_err(|_| AppError::Network("云服务返回的内容无效".into()))?;
    let record = serde_json::to_string(&DeviceRecord {
        base_url: base.to_owned(),
        token: registered.token.clone(),
    })?;
    sqlx::query("INSERT INTO app_settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP")
        .bind(DEVICE_KEY)
        .bind(record)
        .execute(&host.db)
        .await?;
    Ok(registered.token)
}

/// 带设备令牌的 GET；令牌失效（401）时重新登记后再试一次
async fn get_with_device(host: &Host, base: &str, path: &str, timeout: Duration) -> AppResult<String> {
    let mut token = device_token(host, base, None).await?;
    for retry in [true, false] {
        let url = format!("{base}{path}");
        let (status, text) = host.http.send_once(|c| c.get(&url).header("X-Device-Token", &token).timeout(timeout)).await?;
        match status {
            200 => return Ok(text),
            401 if retry => token = device_token(host, base, Some(&token)).await?,
            _ => return Err(AppError::Network(format!("云服务请求失败（{status}）"))),
        }
    }
    unreachable!("最多两次")
}

/// 云服务给出的弹幕结果
#[derive(Debug)]
pub enum CloudDanmaku {
    Comments(Vec<Comment>),
    /// 弹弹play没有对应的番剧或剧集
    Unmatched,
    /// 服务端未配置凭据或上游失败且无缓存
    Unavailable,
}

#[derive(Deserialize)]
struct DanmakuResponse {
    status: String,
    #[serde(default)]
    comments: Vec<CloudComment>,
}

#[derive(Deserialize)]
struct CloudComment {
    time: f64,
    #[serde(default = "default_mode")]
    mode: u8,
    #[serde(default = "default_color")]
    color: u32,
    text: String,
    #[serde(default)]
    source: String,
}

fn default_mode() -> u8 {
    1
}

fn default_color() -> u32 {
    0xFF_FF_FF
}

pub fn parse_danmaku(body: &str) -> AppResult<CloudDanmaku> {
    let resp: DanmakuResponse = serde_json::from_str(body).map_err(|_| AppError::Network("云服务返回的弹幕无效".into()))?;
    Ok(match resp.status.as_str() {
        "ok" => CloudDanmaku::Comments(
            resp.comments
                .into_iter()
                .filter(|c| c.time.is_finite() && c.time >= 0.0 && !c.text.trim().is_empty())
                .map(|c| Comment {
                    time: c.time,
                    mode: if matches!(c.mode, 4 | 5) { c.mode } else { 1 },
                    color: c.color & 0xFF_FF_FF,
                    text: c.text,
                    source: if c.source == "aninest" { Source::Aninest } else { Source::Dandan },
                })
                .collect(),
        ),
        "unmatched" => CloudDanmaku::Unmatched,
        _ => CloudDanmaku::Unavailable,
    })
}

/// 一集远端弹幕的原始响应，供调用方缓存后用 [`parse_danmaku`] 解析。`sort` 是 Bangumi 章节的绝对序号
/// （续作沿用总集数编号时的第二候选）。服务端暂时给不出（未配置、上游失败）时返回错误，调用方据此用旧缓存或降级
pub async fn fetch_danmaku(host: &Host, base: &str, anime_id: i64, key: &EpisodeKey, sort: Option<f64>) -> AppResult<String> {
    let mut path = format!("/v1/danmaku/{anime_id}/{key}");
    if let Some(sort) = sort {
        path.push_str(&format!("?sort={sort}"));
    }
    let body = get_with_device(host, base, &path, DANMAKU_TIMEOUT).await?;
    match parse_danmaku(&body)? {
        CloudDanmaku::Unavailable => Err(AppError::Network("云服务暂时没有这集弹幕".into())),
        _ => Ok(body),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_base_urls() {
        assert_eq!(normalize_base(" https://api.example.com/ "), Some("https://api.example.com".into()));
        assert_eq!(normalize_base("http://127.0.0.1:8080"), Some("http://127.0.0.1:8080".into()));
        assert_eq!(normalize_base(""), None, "空字符串表示关闭");
        assert_eq!(normalize_base("ftp://x"), None);
    }

    #[test]
    fn parses_cloud_danmaku() {
        let body = r#"{"status":"ok","comments":[
            {"time":1.5,"mode":5,"color":255,"text":"顶部","source":"dandan"},
            {"time":2.0,"mode":9,"color":16777216,"text":"平台","source":"aninest"},
            {"time":-1,"mode":1,"color":0,"text":"坏时间","source":"dandan"},
            {"time":3.0,"text":"   "}]}"#;
        let CloudDanmaku::Comments(list) = parse_danmaku(body).unwrap() else {
            panic!("应为弹幕列表")
        };
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].source, Source::Dandan);
        assert_eq!((list[1].mode, list[1].color, list[1].source), (1, 0, Source::Aninest));
        assert!(matches!(
            parse_danmaku(r#"{"status":"unmatched","comments":[]}"#).unwrap(),
            CloudDanmaku::Unmatched
        ));
        assert!(matches!(parse_danmaku(r#"{"status":"failed"}"#).unwrap(), CloudDanmaku::Unavailable));
        assert!(matches!(parse_danmaku(r#"{"status":"unconfigured"}"#).unwrap(), CloudDanmaku::Unavailable));
        assert!(parse_danmaku("<html>").is_err());
    }

    /// 极简的假云服务：登记设备发令牌，令牌被作废后返回 401
    async fn fake_cloud(state: std::sync::Arc<std::sync::Mutex<(u32, String)>>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                let state = state.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let token = req
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().starts_with("x-device-token:").then(|| l[15..].trim().to_owned()));
                    let (status, body) = {
                        let mut st = state.lock().unwrap();
                        if req.starts_with("POST /v1/devices") {
                            st.0 += 1;
                            st.1 = format!("t{}", st.0);
                            (200, format!(r#"{{"deviceId":"00000000-0000-0000-0000-000000000000","token":"{}"}}"#, st.1))
                        } else if token.as_deref() != Some(st.1.as_str()) {
                            (401, r#"{"error":{"code":"unauthorized"}}"#.to_owned())
                        } else if req.starts_with("GET /v1/danmaku/7/ep:1?sort=13 ") {
                            (
                                200,
                                r#"{"status":"ok","comments":[{"time":1,"mode":1,"color":0,"text":"hi","source":"dandan"}]}"#.to_owned(),
                            )
                        } else {
                            (200, r#"{"status":"unmatched","comments":[]}"#.to_owned())
                        }
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}")
    }

    async fn danmaku(host: &Host, base: &str, anime_id: i64, key: &EpisodeKey, sort: Option<f64>) -> AppResult<CloudDanmaku> {
        parse_danmaku(&fetch_danmaku(host, base, anime_id, key, sort).await?)
    }

    #[tokio::test]
    async fn registers_once_and_recovers_from_revoked_token() {
        let tmp = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(tmp.path()).await;
        let state = std::sync::Arc::new(std::sync::Mutex::new((0, String::new())));
        let base = fake_cloud(state.clone()).await;
        let key = EpisodeKey::parse("ep:1").unwrap();

        let CloudDanmaku::Comments(list) = danmaku(&host, &base, 7, &key, Some(13.0)).await.unwrap() else {
            panic!("应有弹幕")
        };
        assert_eq!((list.len(), list[0].source), (1, Source::Dandan));
        assert!(matches!(danmaku(&host, &base, 7, &key, None).await.unwrap(), CloudDanmaku::Unmatched));
        assert_eq!(state.lock().unwrap().0, 1, "令牌存库复用，只登记一次");

        state.lock().unwrap().1 = "revoked".into();
        assert!(matches!(danmaku(&host, &base, 7, &key, Some(13.0)).await.unwrap(), CloudDanmaku::Comments(_)));
        assert_eq!(state.lock().unwrap().0, 2, "令牌失效后重新登记一次");

        // 换了云服务地址：旧令牌不带过去
        let other = fake_cloud(std::sync::Arc::new(std::sync::Mutex::new((0, String::new())))).await;
        assert!(danmaku(&host, &other, 7, &key, Some(13.0)).await.is_ok());

        // 云服务不可达：立即返回错误，由调用方降级
        let started = std::time::Instant::now();
        assert!(danmaku(&host, "http://127.0.0.1:9", 7, &key, None).await.is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}
