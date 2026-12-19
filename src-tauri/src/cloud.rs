//! AniNest 云服务（ADR 0012）：服务端闭源，客户端只用公开接口（`docs/dev/cloud-api.md`）。
//!
//! - 地址：运行时环境变量 `ANINEST_CLOUD_URL` 优先（设为空字符串即关闭），其次是构建时注入的同名变量；
//!   都没有时不使用云服务
//! - 首次用到时匿名登记本设备，令牌存在 `app_settings`（不随导出备份）；服务端不认令牌时重新登记一次
//! - 账号可选：在设置里登录，登录状态不过期，只有退出或服务端吊销才失效；目前只有发弹幕需要登录
//! - 只发一次请求、不重试：云服务不可达时调用方立即降级，任何原有功能都不受影响

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;

use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::danmaku::{Comment, Source};
use crate::library::progress::EpisodeKey;

const ENV: &str = "ANINEST_CLOUD_URL";
const DEVICE_KEY: &str = "cloud_device";
const ACCOUNT_KEY: &str = "cloud_account";
const SHORT_TIMEOUT: Duration = Duration::from_secs(8);
/// 整集弹幕可能有几 MB
const DANMAKU_TIMEOUT: Duration = Duration::from_secs(15);
/// 前台时的心跳间隔；服务端把 5 分钟内有请求的设备算作在线
const HEARTBEAT: Duration = Duration::from_secs(120);
/// 界面多久没调用命令就不算在前台
const ACTIVE_WINDOW_SECS: i64 = 180;

/// 同一时刻只登记一次设备
static REGISTERING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 只接受 HTTPS：登录口令与不过期的登录令牌都经这条连接。本机回环地址可用 HTTP（开发与测试）
fn normalize_base(raw: &str) -> Option<String> {
    let url = raw.trim().trim_end_matches('/');
    let loopback = ["http://127.0.0.1", "http://localhost", "http://[::1]"].iter().any(|p| {
        url.strip_prefix(p)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(':') || rest.starts_with('/'))
    });
    (url.starts_with("https://") || loopback).then(|| url.to_owned())
}

/// 账号只在桌面本地与 Android 独立版提供：服务端版（NAS / Docker，网页与桌面远程共用）由多人使用，
/// 一个服务端实例只有一份本机记录，不能让所有访问者共用同一个账号。服务端版照旧读云端弹幕、发弹幕只存本机
pub fn accounts_supported() -> bool {
    !cfg!(feature = "server")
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

/// 需要登录时的错误：界面据 `field` 引导用户去设置页登录
pub fn login_required() -> AppError {
    AppError::Validation {
        field: "cloudAccount".into(),
        message: "登录 AniNest 账号后才能发弹幕".into(),
        key: Some("cloudLoginRequired"),
        params: Vec::new(),
    }
}

// ---------- 本机记录 ----------

async fn load<T: for<'de> Deserialize<'de>>(db: &SqlitePool, key: &str) -> Option<T> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM app_settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
    serde_json::from_str(&value?).ok()
}

async fn save(db: &SqlitePool, key: &str, value: &impl Serialize) -> AppResult<()> {
    sqlx::query("INSERT INTO app_settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP")
        .bind(key)
        .bind(serde_json::to_string(value)?)
        .execute(db)
        .await?;
    Ok(())
}

async fn remove(db: &SqlitePool, key: &str) -> AppResult<()> {
    sqlx::query("DELETE FROM app_settings WHERE key = ?").bind(key).execute(db).await?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceRecord {
    base_url: String,
    token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub email: String,
    pub display_name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountRecord {
    base_url: String,
    token: String,
    user: AccountView,
}

/// 当前服务地址下登录的账号
async fn account(db: &SqlitePool, base: &str) -> Option<AccountRecord> {
    load::<AccountRecord>(db, ACCOUNT_KEY).await.filter(|a| a.base_url == base)
}

// ---------- 请求 ----------

/// 本设备的令牌；`stale` 是服务端刚拒绝的旧令牌，此时重新登记
async fn device_token(host: &Host, base: &str, stale: Option<&str>) -> AppResult<String> {
    let _guard = REGISTERING.lock().await;
    if let Some(record) = load::<DeviceRecord>(&host.db, DEVICE_KEY).await
        && record.base_url == base
        && Some(record.token.as_str()) != stale
    {
        return Ok(record.token);
    }
    let body = json!({ "platform": platform(), "appVersion": env!("CARGO_PKG_VERSION") });
    let (status, text) = host
        .http
        .send_once(|c| c.post(format!("{base}/v1/devices")).json(&body).timeout(SHORT_TIMEOUT))
        .await?;
    if status != 200 {
        return Err(AppError::Network(format!("云服务登记设备失败（{status}）")));
    }
    #[derive(Deserialize)]
    struct Registered {
        token: String,
    }
    let registered: Registered = serde_json::from_str(&text).map_err(|_| AppError::Network("云服务返回的内容无效".into()))?;
    save(
        &host.db,
        DEVICE_KEY,
        &DeviceRecord {
            base_url: base.to_owned(),
            token: registered.token.clone(),
        },
    )
    .await?;
    Ok(registered.token)
}

/// 服务端错误响应 `{"error": {"code", "message"}}`
fn error_of(text: &str) -> (String, Option<String>) {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let code = v["error"]["code"].as_str().unwrap_or_default().to_owned();
    (code, v["error"]["message"].as_str().map(str::to_owned))
}

/// 带设备令牌（和可选的登录令牌）的请求；设备令牌失效时重新登记后再试一次。返回状态码与正文
async fn request(
    host: &Host,
    base: &str,
    method: reqwest::Method,
    path: &str,
    body: Option<&Value>,
    session: Option<&str>,
    timeout: Duration,
) -> AppResult<(u16, String)> {
    let mut token = device_token(host, base, None).await?;
    let url = format!("{base}{path}");
    let mut retried = false;
    loop {
        let (status, text) = host
            .http
            .send_once(|c| {
                let mut req = c.request(method.clone(), &url).header("X-Device-Token", &token).timeout(timeout);
                if let Some(s) = session {
                    req = req.bearer_auth(s);
                }
                if let Some(b) = body {
                    req = req.json(b);
                }
                req
            })
            .await?;
        if status == 401 && !retried && error_of(&text).0 == "unauthorized" {
            retried = true;
            token = device_token(host, base, Some(&token)).await?;
            continue;
        }
        return Ok((status, text));
    }
}

/// 非 2xx 转为错误：服务端给出的说明（邮箱已注册、密码不对等）原样给界面
fn check(status: u16, text: &str) -> AppResult<()> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    let (code, message) = error_of(text);
    let message = message.unwrap_or_else(|| format!("云服务请求失败（{status}）"));
    Err(match (status, code.as_str()) {
        (400 | 401 | 403 | 409 | 429, _) => AppError::validation("cloud", message),
        _ => AppError::Network(message),
    })
}

// ---------- 账号 ----------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudStatus {
    /// 这个版本可以登录 AniNest 账号（接入了云服务，且不是服务端版）
    pub available: bool,
    pub account: Option<AccountView>,
}

pub async fn status(host: &Host) -> CloudStatus {
    status_at(host, base_url().as_deref()).await
}

async fn status_at(host: &Host, base: Option<&str>) -> CloudStatus {
    let Some(base) = base.filter(|_| accounts_supported()) else {
        return CloudStatus {
            available: false,
            account: None,
        };
    };
    CloudStatus {
        available: true,
        account: account(&host.db, base).await.map(|a| a.user),
    }
}

fn require_base() -> AppResult<String> {
    base_url()
        .filter(|_| accounts_supported())
        .ok_or_else(|| AppError::validation("cloud", "这个版本不提供 AniNest 账号"))
}

#[derive(Deserialize)]
struct AuthResponse {
    token: String,
    user: AccountView,
}

async fn authenticate(host: &Host, base: &str, path: &str, body: Value) -> AppResult<AccountView> {
    let (status, text) = request(host, base, reqwest::Method::POST, path, Some(&body), None, SHORT_TIMEOUT).await?;
    check(status, &text)?;
    let auth: AuthResponse = serde_json::from_str(&text).map_err(|_| AppError::Network("云服务返回的内容无效".into()))?;
    save(
        &host.db,
        ACCOUNT_KEY,
        &AccountRecord {
            base_url: base.to_owned(),
            token: auth.token,
            user: auth.user.clone(),
        },
    )
    .await?;
    Ok(auth.user)
}

pub async fn register(host: &Host, email: &str, password: &str, display_name: &str) -> AppResult<AccountView> {
    authenticate(
        host,
        &require_base()?,
        "/v1/auth/register",
        json!({ "email": email, "password": password, "displayName": display_name }),
    )
    .await
}

pub async fn login(host: &Host, email: &str, password: &str) -> AppResult<AccountView> {
    login_at(host, &require_base()?, email, password).await
}

async fn login_at(host: &Host, base: &str, email: &str, password: &str) -> AppResult<AccountView> {
    authenticate(host, base, "/v1/auth/login", json!({ "email": email, "password": password })).await
}

/// 退出：先清本机，再尽量通知服务端吊销（服务端不通也算退出成功）
pub async fn logout(host: &Host) -> AppResult<()> {
    logout_at(host, base_url().as_deref()).await
}

async fn logout_at(host: &Host, base: Option<&str>) -> AppResult<()> {
    let Some(base) = base else { return remove(&host.db, ACCOUNT_KEY).await };
    let record = account(&host.db, base).await;
    remove(&host.db, ACCOUNT_KEY).await?;
    if let Some(record) = record
        && let Err(e) = request(
            host,
            base,
            reqwest::Method::POST,
            "/v1/auth/logout",
            Some(&json!({})),
            Some(&record.token),
            SHORT_TIMEOUT,
        )
        .await
    {
        tracing::warn!(error = %e, "通知云服务退出失败");
    }
    Ok(())
}

// ---------- 心跳 ----------

/// 界面在前台时定时报到一次，服务端据此统计在线人数；失败静默
pub fn spawn_heartbeat(host: Host) {
    if base_url().is_none() {
        return;
    }
    Host::spawn(async move {
        let cancel = host.cancel_token().clone();
        loop {
            if let Some(base) = base_url()
                && chrono::Utc::now().timestamp() - host.ui_active_at.load(Ordering::Relaxed) <= ACTIVE_WINDOW_SECS
                && foreground()
            {
                heartbeat(&host, &base).await;
            }
            tokio::select! {
                _ = tokio::time::sleep(HEARTBEAT) => {}
                _ = cancel.cancelled() => break,
            }
        }
    });
}

/// 报到一次；登录已被服务端吊销时清掉本机账号，改以游客身份再报到
async fn heartbeat(host: &Host, base: &str) {
    let session = account(&host.db, base).await.map(|a| a.token);
    let ping = |session: Option<String>| async move { request(host, base, reqwest::Method::POST, "/v1/ping", None, session.as_deref(), SHORT_TIMEOUT).await };
    match ping(session.clone()).await {
        Ok((401, text)) if session.is_some() && error_of(&text).0 == "session_invalid" => {
            tracing::info!("云服务登录已失效，退出本机账号");
            if let Err(e) = remove(&host.db, ACCOUNT_KEY).await {
                tracing::warn!(error = %e, "清除本机账号失败");
            }
            let _ = ping(None).await;
        }
        Ok(_) => {}
        Err(e) => tracing::debug!(error = %e, "云服务心跳失败"),
    }
}

/// Android 只在前台活动；其他平台以界面是否在调用命令为准
fn foreground() -> bool {
    #[cfg(target_os = "android")]
    return crate::android::check_active().is_ok();
    #[cfg(not(target_os = "android"))]
    true
}

// ---------- 弹幕 ----------

/// 云服务给出的弹幕结果
#[derive(Debug)]
pub enum CloudDanmaku {
    Comments(Vec<Comment>),
    /// 弹弹play没有对应的番剧或剧集，也没有平台用户弹幕
    Unmatched,
    /// 服务端暂时给不出（未配置凭据或上游失败且无缓存），也没有平台用户弹幕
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

fn to_comment(c: CloudComment) -> Option<Comment> {
    (c.time.is_finite() && c.time >= 0.0 && !c.text.trim().is_empty()).then(|| Comment {
        time: c.time,
        mode: if matches!(c.mode, 4 | 5) { c.mode } else { 1 },
        color: c.color & 0xFF_FF_FF,
        text: c.text,
        source: if c.source == "aninest" { Source::Aninest } else { Source::Dandan },
    })
}

/// `status` 只描述弹弹play部分；有平台用户弹幕时照样显示
pub fn parse_danmaku(body: &str) -> AppResult<CloudDanmaku> {
    let resp: DanmakuResponse = serde_json::from_str(body).map_err(|_| AppError::Network("云服务返回的弹幕无效".into()))?;
    let list: Vec<Comment> = resp.comments.into_iter().filter_map(to_comment).collect();
    Ok(match resp.status.as_str() {
        "ok" => CloudDanmaku::Comments(list),
        _ if !list.is_empty() => CloudDanmaku::Comments(list),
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
    let (status, body) = request(host, base, reqwest::Method::GET, &path, None, None, DANMAKU_TIMEOUT).await?;
    check(status, &body).map_err(|e| AppError::Network(e.to_string()))?;
    match parse_danmaku(&body)? {
        CloudDanmaku::Unavailable => Err(AppError::Network("云服务暂时没有这集弹幕".into())),
        _ => Ok(body),
    }
}

/// 每次发送一个新编号；服务端按（账号，编号）去重
fn client_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default() as u64;
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    let hi = nanos;
    let lo = (pid << 32) ^ seq ^ 0x8000_0000_0000_0000;
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        hi >> 32,
        (hi >> 16) & 0xFFFF,
        hi & 0x0FFF,
        (lo >> 48) & 0xFFFF,
        lo & 0xFFFF_FFFF_FFFF
    )
}

/// 以登录账号发平台弹幕，所有人可见。未登录或登录已失效时返回 [`login_required`]
pub async fn send_danmaku(host: &Host, base: &str, anime_id: i64, key: &EpisodeKey, comment: &Comment) -> AppResult<Comment> {
    let Some(record) = account(&host.db, base).await else {
        return Err(login_required());
    };
    let body = json!({ "time": comment.time, "mode": comment.mode, "color": comment.color, "text": comment.text, "clientId": client_id() });
    let (status, text) = request(
        host,
        base,
        reqwest::Method::POST,
        &format!("/v1/danmaku/{anime_id}/{key}"),
        Some(&body),
        Some(&record.token),
        SHORT_TIMEOUT,
    )
    .await?;
    if status == 401 && error_of(&text).0 == "session_invalid" {
        remove(&host.db, ACCOUNT_KEY).await?;
        return Err(login_required());
    }
    check(status, &text)?;
    let sent: CloudComment = serde_json::from_str(&text).map_err(|_| AppError::Network("云服务返回的内容无效".into()))?;
    to_comment(sent).ok_or_else(|| AppError::Network("云服务返回的内容无效".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_base_urls() {
        assert_eq!(normalize_base(" https://api.example.com/ "), Some("https://api.example.com".into()));
        assert_eq!(normalize_base("http://127.0.0.1:8080"), Some("http://127.0.0.1:8080".into()));
        assert_eq!(normalize_base("http://localhost"), Some("http://localhost".into()));
        assert_eq!(normalize_base("http://35.1.2.3:8000"), None, "公网地址必须 HTTPS");
        assert_eq!(normalize_base("http://localhost.evil.com"), None);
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
                    let header = |name: &str| {
                        req.lines()
                            .find_map(|l| l.to_ascii_lowercase().starts_with(name).then(|| l[name.len()..].trim().to_owned()))
                    };
                    let token = header("x-device-token:");
                    let session = header("authorization:");
                    let (status, body) = {
                        let mut st = state.lock().unwrap();
                        if req.starts_with("POST /v1/devices") {
                            st.0 += 1;
                            st.1 = format!("t{}", st.0);
                            (200, format!(r#"{{"deviceId":"00000000-0000-0000-0000-000000000000","token":"{}"}}"#, st.1))
                        } else if token.as_deref() != Some(st.1.as_str()) {
                            (401, r#"{"error":{"code":"unauthorized"}}"#.to_owned())
                        } else if req.starts_with("POST /v1/auth/login") {
                            if req.contains("\"password\":\"right\"") {
                                (200, r#"{"token":"s1","user":{"id":1,"email":"a@b.com","displayName":"番友"}}"#.to_owned())
                            } else {
                                (401, r#"{"error":{"code":"invalid_credentials","message":"邮箱或密码不正确"}}"#.to_owned())
                            }
                        } else if req.starts_with("POST /v1/danmaku/7/ep:1") {
                            if session.as_deref() == Some("Bearer s1") {
                                (
                                    200,
                                    r#"{"time":3,"mode":1,"color":255,"text":"hi","source":"aninest","id":9,"user":"番友"}"#.to_owned(),
                                )
                            } else {
                                (401, r#"{"error":{"code":"session_invalid"}}"#.to_owned())
                            }
                        } else if req.starts_with("POST /v1/ping") || req.starts_with("POST /v1/auth/logout") {
                            (204, String::new())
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

        // 账号：密码错误给出服务端说明；登录后发弹幕带平台来源
        let comment = Comment {
            time: 3.0,
            mode: 1,
            color: 255,
            text: "hi".into(),
            source: Source::Local,
        };
        let err = send_danmaku(&host, &base, 7, &key, &comment).await.unwrap_err();
        assert!(
            matches!(&err, AppError::Validation { field, .. } if field == "cloudAccount"),
            "未登录要引导登录"
        );
        let err = login_at(&host, &base, "a@b.com", "wrong").await.unwrap_err();
        assert_eq!(err.to_string(), "邮箱或密码不正确");
        assert_eq!(login_at(&host, &base, "a@b.com", "right").await.unwrap().display_name, "番友");
        assert_eq!(status_at(&host, Some(&base)).await.account.map(|a| a.email), Some("a@b.com".into()));
        let sent = send_danmaku(&host, &base, 7, &key, &comment).await.unwrap();
        assert_eq!(sent.source, Source::Aninest);
        // 服务端吊销了登录：清掉本机账号并引导重新登录
        sqlx::query("UPDATE app_settings SET value = replace(value, '\"s1\"', '\"gone\"') WHERE key = 'cloud_account'")
            .execute(&host.db)
            .await
            .unwrap();
        let err = send_danmaku(&host, &base, 7, &key, &comment).await.unwrap_err();
        assert!(matches!(&err, AppError::Validation { field, .. } if field == "cloudAccount"));
        assert!(status_at(&host, Some(&base)).await.account.is_none());
        login_at(&host, &base, "a@b.com", "right").await.unwrap();
        logout_at(&host, Some(&base)).await.unwrap();
        assert!(status_at(&host, Some(&base)).await.account.is_none());

        // 换了云服务地址：旧令牌不带过去
        let other = fake_cloud(std::sync::Arc::new(std::sync::Mutex::new((0, String::new())))).await;
        assert!(danmaku(&host, &other, 7, &key, Some(13.0)).await.is_ok());

        // 云服务不可达：立即返回错误，由调用方降级
        let started = std::time::Instant::now();
        assert!(danmaku(&host, "http://127.0.0.1:9", 7, &key, None).await.is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}
