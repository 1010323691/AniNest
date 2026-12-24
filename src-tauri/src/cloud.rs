//! AniNest 云服务（ADR 0012）：服务端闭源，客户端只用公开接口（`docs/dev/cloud-api.md`）。
//!
//! - 地址：运行时环境变量 `ANINEST_CLOUD_URL` 优先（设为空字符串即关闭），其次是构建时注入的同名变量；
//!   都没有时不使用云服务
//! - 首次用到时匿名登记本设备，令牌存在 `app_settings`（不随导出备份）；服务端不认令牌时重新登记一次
//! - 账号可选：在设置里登录，登录状态不过期，只有退出或服务端吊销才失效；看、发云端弹幕都要登录，
//!   未登录时只用到登记设备、注册、登录和心跳。
//!   登录令牌桌面版放系统安全存储，服务端版放数据目录里仅属主可读的文件，Android 独立版放应用私有目录里的数据库（ADR 0012）
//! - 服务端版（NAS / Docker）整个实例登录一个账号：网页与桌面远程的访问者共用它的追番、进度和弹幕身份
//! - 请求不跟随重定向：令牌与口令只发给配置的地址，3xx 按失败处理
//! - 只发一次请求、不重试：云服务不可达时调用方立即降级，任何原有功能都不受影响

mod merge;
pub mod sync;

use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;

use crate::config::secret;
use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::danmaku::{Comment, Source};
use crate::library::progress::EpisodeKey;

const ENV: &str = "ANINEST_CLOUD_URL";
const DEVICE_KEY: &str = "cloud_device";
const ACCOUNT_KEY: &str = "cloud_account";
/// 登录引导只出现一次：看过引导、或登录过账号后记下
const GUIDE_KEY: &str = "cloud_login_guide_done";
const SHORT_TIMEOUT: Duration = Duration::from_secs(8);
/// 整集弹幕可能有几 MB
const DANMAKU_TIMEOUT: Duration = Duration::from_secs(15);
/// 前台时的心跳间隔；服务端把 5 分钟内有请求的设备算作在线
const HEARTBEAT: Duration = Duration::from_secs(120);
/// 界面多久没调用命令就不算在前台
const ACTIVE_WINDOW_SECS: i64 = 180;

/// 同一时刻只登记一次设备
static REGISTERING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// 登记设备失败后的退避：首次等这么久，之后每次翻倍，最多等 [`REGISTER_BACKOFF_MAX`]
const REGISTER_BACKOFF_FIRST: Duration = Duration::from_secs(10);
const REGISTER_BACKOFF_MAX: Duration = Duration::from_secs(5 * 60);

/// 登录令牌是否单独存放、不进数据库（见 [`secret`]）：桌面本地版放 macOS 钥匙串或 Windows 凭据管理器，
/// 服务端版放 `config/cloud-session`（仅属主可读）。Android 独立版没有可用的封装，
/// 留在应用私有目录里的数据库（应用已关闭备份）
const SESSION_IN_SECURE_STORE: bool = !cfg!(target_os = "android");

/// 账号记录的读、写、清除串行进行，按令牌条件清除时不会误删刚登录的新账号。
/// 顺带缓存从安全存储读出的令牌，免得心跳每次都读钥匙串：外层 `None` 表示还没读过
static ACCOUNT: tokio::sync::Mutex<Option<Option<String>>> = tokio::sync::Mutex::const_new(None);

/// 只接受 HTTPS：登录口令与不过期的登录令牌都经这条连接。本机回环地址可用 HTTP（开发与测试）
fn normalize_base(raw: &str) -> Option<String> {
    let url = raw.trim().trim_end_matches('/');
    let loopback = ["http://127.0.0.1", "http://localhost", "http://[::1]"].iter().any(|p| {
        url.strip_prefix(p)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(':') || rest.starts_with('/'))
    });
    (url.starts_with("https://") || loopback).then(|| url.to_owned())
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
    /// 只有 Android 独立版把令牌存在这里；其他版本单独存放，桌面旧版本留在库里的令牌读取时迁走
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    user: AccountView,
}

/// 当前登录的账号与令牌
struct Session {
    token: String,
    user: AccountView,
}

/// 当前服务地址下登录的账号；没登录、换了服务地址或令牌已不在时为 None
async fn session(db: &SqlitePool, base: &str) -> Option<Session> {
    let mut cache = ACCOUNT.lock().await;
    session_locked(db, base, &mut cache).await
}

async fn session_locked(db: &SqlitePool, base: &str, cache: &mut Option<Option<String>>) -> Option<Session> {
    let record = load::<AccountRecord>(db, ACCOUNT_KEY).await?;
    if record.base_url != base {
        // 换了服务地址：旧地址的账号已不可用；顺手去掉旧版本留在库里的明文令牌
        if SESSION_IN_SECURE_STORE
            && record.token.is_some()
            && let Err(e) = remove(db, ACCOUNT_KEY).await
        {
            tracing::warn!(error = %e, "从数据库移除旧登录令牌失败");
        }
        return None;
    }
    if !SESSION_IN_SECURE_STORE {
        return record.token.map(|token| Session { token, user: record.user });
    }
    if let Some(legacy) = record.token {
        // 旧版本把令牌明文存在库里：迁到安全存储并从库里去掉；迁不动时这次照用，下次再试
        match secret::store_cloud_session(Some(&legacy)) {
            Ok(()) => {
                *cache = Some(Some(legacy.clone()));
                let cleaned = AccountRecord {
                    base_url: record.base_url,
                    token: None,
                    user: record.user.clone(),
                };
                if let Err(e) = save(db, ACCOUNT_KEY, &cleaned).await {
                    tracing::warn!(error = %e, "从数据库移除旧登录令牌失败");
                }
            }
            Err(e) => tracing::warn!(error = %e, "迁移登录令牌到系统凭据存储失败"),
        }
        return Some(Session {
            token: legacy,
            user: record.user,
        });
    }
    let token = match cache {
        Some(t) => t.clone(),
        None => {
            let t = secret::load_cloud_session();
            *cache = Some(t.clone());
            t
        }
    }?;
    Some(Session { token, user: record.user })
}

/// 能不能用云端弹幕：已在这个服务地址登录
pub async fn signed_in(host: &Host, base: &str) -> bool {
    session(&host.db, base).await.is_some()
}

/// 记下新登录的账号：令牌进安全存储（写不进去就算登录失败，不退回明文），库里只留地址与账号信息
async fn save_session(db: &SqlitePool, base: &str, token: String, user: AccountView) -> AppResult<()> {
    let mut cache = ACCOUNT.lock().await;
    let token = if SESSION_IN_SECURE_STORE {
        secret::store_cloud_session(Some(&token))?;
        *cache = Some(Some(token));
        None
    } else {
        Some(token)
    };
    save(
        db,
        ACCOUNT_KEY,
        &AccountRecord {
            base_url: base.to_owned(),
            token,
            user,
        },
    )
    .await
}

/// 清除本机账号。`only_token`：只在本机记录仍是这个令牌时才清（服务端说某个令牌失效时，
/// 期间用户可能已重新登录，不能把新登录一起清掉）。返回是否清除了
async fn clear_session(db: &SqlitePool, base: Option<&str>, only_token: Option<&str>) -> AppResult<bool> {
    let mut cache = ACCOUNT.lock().await;
    if let Some(expected) = only_token {
        let current = match base {
            Some(base) => session_locked(db, base, &mut cache).await,
            None => None,
        };
        if current.as_ref().map(|s| s.token.as_str()) != Some(expected) {
            return Ok(false);
        }
    }
    if load::<AccountRecord>(db, ACCOUNT_KEY).await.is_some() {
        // 登录过的人知道账号在哪，退出或失效后不再弹登录引导
        save(db, GUIDE_KEY, &true).await?;
    }
    remove(db, ACCOUNT_KEY).await?;
    if SESSION_IN_SECURE_STORE {
        *cache = Some(None);
        if let Err(e) = secret::store_cloud_session(None) {
            tracing::warn!(error = %e, "清除系统凭据存储里的登录令牌失败");
        }
    }
    Ok(true)
}

// ---------- 设备登记退避 ----------

struct RegisterBackoff {
    base: String,
    failures: u32,
    until: Instant,
}

static REGISTER_BACKOFF: StdMutex<Option<RegisterBackoff>> = StdMutex::new(None);

/// 这个服务地址的设备登记还在退避期内
fn register_paused(base: &str) -> bool {
    let guard = REGISTER_BACKOFF.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_ref().is_some_and(|b| b.base == base && Instant::now() < b.until)
}

fn register_finished(base: &str, ok: bool) {
    let mut guard = REGISTER_BACKOFF.lock().unwrap_or_else(|e| e.into_inner());
    if ok {
        if guard.as_ref().is_some_and(|b| b.base == base) {
            *guard = None;
        }
        return;
    }
    let failures = guard.as_ref().filter(|b| b.base == base).map_or(0, |b| b.failures).saturating_add(1);
    *guard = Some(RegisterBackoff {
        base: base.to_owned(),
        failures,
        until: Instant::now() + register_delay(failures),
    });
}

/// 第 n 次连续失败后的等待时间：10 秒起每次翻倍，最多 5 分钟
fn register_delay(failures: u32) -> Duration {
    let factor = 1u32.checked_shl(failures.saturating_sub(1).min(16)).unwrap_or(u32::MAX);
    REGISTER_BACKOFF_FIRST.saturating_mul(factor).min(REGISTER_BACKOFF_MAX)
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
    // 云服务不可达或限流时不反复登记：退避期内直接按网络错误降级
    if register_paused(base) {
        return Err(AppError::Network("云服务暂不可用，稍后再试".into()));
    }
    let registered = register_device(host, base).await;
    register_finished(base, registered.is_ok());
    let token = registered?;
    save(
        &host.db,
        DEVICE_KEY,
        &DeviceRecord {
            base_url: base.to_owned(),
            token: token.clone(),
        },
    )
    .await?;
    Ok(token)
}

async fn register_device(host: &Host, base: &str) -> AppResult<String> {
    let body = json!({ "platform": platform(), "appVersion": env!("CARGO_PKG_VERSION") });
    let (status, text) = host
        .http
        .send_once_no_redirect(|c| c.post(format!("{base}/v1/devices")).json(&body).timeout(SHORT_TIMEOUT))
        .await?;
    if status != 200 {
        return Err(AppError::Network(format!("云服务登记设备失败（{status}）")));
    }
    #[derive(Deserialize)]
    struct Registered {
        token: String,
    }
    let registered: Registered = serde_json::from_str(&text).map_err(|_| AppError::Network("云服务返回的内容无效".into()))?;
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
            .send_once_no_redirect(|c| {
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
        // 不跟随重定向：令牌与请求体（可能含密码）只发给配置的地址
        if (300..400).contains(&status) {
            return Err(AppError::Network(format!("云服务返回了重定向（{status}），已拒绝")));
        }
        if status == 401 && !retried && error_of(&text).0 == "unauthorized" {
            retried = true;
            token = device_token(host, base, Some(&token)).await?;
            continue;
        }
        return Ok((status, text));
    }
}

/// 服务端错误码（`docs/dev/cloud-api.md`）对应的界面文案键（`errors.<键>`）
fn error_key(code: &str) -> Option<&'static str> {
    Some(match code {
        "email_taken" => "cloudEmailTaken",
        "invalid_email" => "cloudInvalidEmail",
        "invalid_code" => "cloudInvalidCode",
        "mail_unavailable" => "cloudMailUnavailable",
        "invalid_credentials" => "cloudInvalidCredentials",
        "banned" => "cloudBanned",
        "rate_limited" => "cloudRateLimited",
        "session_invalid" => "cloudSessionInvalid",
        "daily_limit" => "cloudDailyLimit",
        "episode_limit" => "cloudEpisodeLimit",
        _ => return None,
    })
}

/// 非 2xx 转为错误：已知错误码带翻译键给界面（服务端说明留作中文原文）；未知的 4xx 与 5xx 也带兜底键。
/// 4xx 是校验错误（发弹幕时直接提示，不退回只存本机），其余按网络错误
fn check(status: u16, text: &str) -> AppResult<()> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    let (code, message) = error_of(text);
    let message = message.unwrap_or_else(|| format!("云服务请求失败（{status}）"));
    Err(match error_key(&code) {
        Some(key) => AppError::validation_t("cloud", key, &[], message),
        None if (400..500).contains(&status) => AppError::validation_t("cloud", "cloudRequestFailed", &[("status", status.to_string())], message),
        None => AppError::Localized {
            code: "network",
            key: "cloudServerError",
            message,
        },
    })
}

/// 登录、注册连不上云服务时给界面可翻译的说明
fn unreachable(e: AppError) -> AppError {
    match e {
        AppError::Network(message) => AppError::Localized {
            code: "network",
            key: "cloudUnreachable",
            message,
        },
        other => other,
    }
}

// ---------- 账号 ----------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudStatus {
    /// 这个版本可以登录 AniNest 账号（接入了云服务）
    pub available: bool,
    pub account: Option<AccountView>,
    /// 还没登录过、也没看过登录引导：界面弹一次
    pub login_guide: bool,
}

pub async fn status(host: &Host) -> CloudStatus {
    status_at(host, base_url().as_deref()).await
}

async fn status_at(host: &Host, base: Option<&str>) -> CloudStatus {
    let Some(base) = base else {
        return CloudStatus {
            available: false,
            account: None,
            login_guide: false,
        };
    };
    let account = session(&host.db, base).await.map(|s| s.user);
    // 1.2.x 退出时不留引导标记，但登录后的同步记录会一直在，有它就是登录过
    let login_guide = account.is_none() && load::<bool>(&host.db, GUIDE_KEY).await.is_none() && load::<Value>(&host.db, sync::STATE_KEY).await.is_none();
    CloudStatus {
        available: true,
        account,
        login_guide,
    }
}

/// 登录引导已经看过，不再弹出
pub async fn finish_login_guide(host: &Host) -> AppResult<()> {
    save(&host.db, GUIDE_KEY, &true).await
}

fn require_base() -> AppResult<String> {
    base_url().ok_or_else(|| AppError::validation_t("cloud", "cloudUnavailable", &[], "这个版本不提供 AniNest 账号"))
}

#[derive(Deserialize)]
struct AuthResponse {
    token: String,
    user: AccountView,
}

async fn authenticate(host: &Host, base: &str, path: &str, body: Value) -> AppResult<AccountView> {
    let (status, text) = request(host, base, reqwest::Method::POST, path, Some(&body), None, SHORT_TIMEOUT)
        .await
        .map_err(unreachable)?;
    check(status, &text)?;
    let auth: AuthResponse = serde_json::from_str(&text).map_err(|_| unreachable(AppError::Network("云服务返回的内容无效".into())))?;
    save_session(&host.db, base, auth.token, auth.user.clone()).await?;
    Ok(auth.user)
}

/// 按接口约定检查新密码：8–128 字符
fn check_new_password(password: &str) -> AppResult<()> {
    if !(8..=128).contains(&password.chars().count()) {
        return Err(AppError::validation_t("password", "cloudPasswordLength", &[], "密码需要 8–128 个字符"));
    }
    Ok(())
}

/// 注册前检查：新密码，昵称去掉首尾空白后 1–20 字符
fn check_registration(password: &str, display_name: &str) -> AppResult<()> {
    check_new_password(password)?;
    if !(1..=20).contains(&display_name.trim().chars().count()) {
        return Err(AppError::validation_t("displayName", "cloudNameLength", &[], "昵称需要 1–20 个字"));
    }
    Ok(())
}

/// 邮件验证码的用途
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodePurpose {
    Register,
    /// 忘记密码、登录后改密码共用
    Reset,
}

/// 让云服务把验证码发到邮箱。服务端不透露邮箱是否注册过，成功不代表一定有信
pub async fn send_code(host: &Host, email: &str, purpose: CodePurpose) -> AppResult<()> {
    send_code_at(host, &require_base()?, email, purpose).await
}

async fn send_code_at(host: &Host, base: &str, email: &str, purpose: CodePurpose) -> AppResult<()> {
    let body = json!({ "email": email, "purpose": purpose });
    let (status, text) = request(host, base, reqwest::Method::POST, "/v1/auth/code", Some(&body), None, SHORT_TIMEOUT)
        .await
        .map_err(unreachable)?;
    check(status, &text)
}

/// 用邮件验证码设新密码：服务端吊销所有设备的旧登录，这台设备换成新登录
pub async fn reset_password(host: &Host, email: &str, code: &str, password: &str) -> AppResult<AccountView> {
    reset_password_at(host, &require_base()?, email, code, password).await
}

async fn reset_password_at(host: &Host, base: &str, email: &str, code: &str, password: &str) -> AppResult<AccountView> {
    check_new_password(password)?;
    authenticate(
        host,
        base,
        "/v1/auth/reset",
        json!({ "email": email, "code": code.trim(), "password": password }),
    )
    .await
}

pub async fn register(host: &Host, email: &str, password: &str, display_name: &str, code: &str) -> AppResult<AccountView> {
    register_at(host, &require_base()?, email, password, display_name, code).await
}

async fn register_at(host: &Host, base: &str, email: &str, password: &str, display_name: &str, code: &str) -> AppResult<AccountView> {
    check_registration(password, display_name)?;
    authenticate(
        host,
        base,
        "/v1/auth/register",
        json!({ "email": email, "password": password, "displayName": display_name.trim(), "code": code.trim() }),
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
    let Some(base) = base else {
        clear_session(&host.db, None, None).await?;
        return Ok(());
    };
    let current = session(&host.db, base).await;
    clear_session(&host.db, Some(base), None).await?;
    if let Some(current) = current
        && let Err(e) = request(
            host,
            base,
            reqwest::Method::POST,
            "/v1/auth/logout",
            Some(&json!({})),
            Some(&current.token),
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

/// 报到一次；登录已被服务端吊销时清掉本机账号（期间已重新登录的不清），改以游客身份再报到
async fn heartbeat(host: &Host, base: &str) {
    let token = session(&host.db, base).await.map(|s| s.token);
    let ping = |session: Option<String>| async move { request(host, base, reqwest::Method::POST, "/v1/ping", None, session.as_deref(), SHORT_TIMEOUT).await };
    match ping(token.clone()).await {
        Ok((401, text)) if token.is_some() && error_of(&text).0 == "session_invalid" => {
            match clear_session(&host.db, Some(base), token.as_deref()).await {
                Ok(true) => tracing::info!("云服务登录已失效，退出本机账号"),
                Ok(false) => {}
                Err(e) => tracing::warn!(error = %e, "清除本机账号失败"),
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
/// （续作沿用总集数编号时的第二候选）。服务端暂时给不出（未配置、上游失败）时返回错误，调用方据此用旧缓存或降级。
/// 未登录时不发请求；登录已失效时清掉本机账号，两者都返回 [`login_required`]
pub async fn fetch_danmaku(host: &Host, base: &str, anime_id: i64, key: &EpisodeKey, sort: Option<f64>) -> AppResult<String> {
    let Some(current) = session(&host.db, base).await else {
        return Err(login_required());
    };
    let mut path = format!("/v1/danmaku/{anime_id}/{key}");
    if let Some(sort) = sort {
        path.push_str(&format!("?sort={sort}"));
    }
    let (status, body) = request(host, base, reqwest::Method::GET, &path, None, Some(&current.token), DANMAKU_TIMEOUT).await?;
    if status == 401 && error_of(&body).0 == "session_invalid" {
        clear_session(&host.db, Some(base), Some(&current.token)).await?;
        return Err(login_required());
    }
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
    let Some(current) = session(&host.db, base).await else {
        return Err(login_required());
    };
    let body = json!({ "time": comment.time, "mode": comment.mode, "color": comment.color, "text": comment.text, "clientId": client_id() });
    let (status, text) = request(
        host,
        base,
        reqwest::Method::POST,
        &format!("/v1/danmaku/{anime_id}/{key}"),
        Some(&body),
        Some(&current.token),
        SHORT_TIMEOUT,
    )
    .await?;
    if status == 401 && error_of(&text).0 == "session_invalid" {
        clear_session(&host.db, Some(base), Some(&current.token)).await?;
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

    /// 假云服务的状态
    #[derive(Default)]
    struct Fake {
        /// 登记过几次设备
        registered: u32,
        /// 当前有效的设备令牌；以 `429` 开头时登记一律返回 429
        token: String,
        /// 签发过几个登录令牌
        sessions: u32,
        /// 仍有效的登录令牌
        valid: Vec<String>,
    }

    type FakeState = std::sync::Arc<std::sync::Mutex<Fake>>;

    fn fake_state(token: &str) -> FakeState {
        std::sync::Arc::new(std::sync::Mutex::new(Fake {
            token: token.into(),
            ..Default::default()
        }))
    }

    /// 极简的假云服务：登记设备发令牌，令牌被作废后返回 401；登录签发新令牌，吊销后返回 session_invalid
    async fn fake_cloud(state: FakeState) -> String {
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
                    let session = header("authorization:").and_then(|s| s.strip_prefix("Bearer ").map(str::to_owned));
                    let mut extra = String::new();
                    let (status, body) = {
                        let mut st = state.lock().unwrap();
                        if req.starts_with("POST /v1/devices") {
                            st.registered += 1;
                            if st.token.starts_with("429") {
                                (429, r#"{"error":{"code":"rate_limited"}}"#.to_owned())
                            } else {
                                st.token = format!("t{}", st.registered);
                                (200, format!(r#"{{"deviceId":"00000000-0000-0000-0000-000000000000","token":"{}"}}"#, st.token))
                            }
                        } else if token.as_deref() != Some(st.token.as_str()) {
                            (401, r#"{"error":{"code":"unauthorized"}}"#.to_owned())
                        } else if req.starts_with("POST /v1/auth/login") {
                            if req.contains("\"password\":\"right\"") {
                                st.sessions += 1;
                                let s = format!("s{}", st.sessions);
                                st.valid.push(s.clone());
                                (200, format!(r#"{{"token":"{s}","user":{{"id":1,"email":"a@b.com","displayName":"番友"}}}}"#))
                            } else {
                                (401, r#"{"error":{"code":"invalid_credentials","message":"邮箱或密码不正确"}}"#.to_owned())
                            }
                        } else if req.starts_with("POST /v1/auth/code") {
                            if req.contains("\"purpose\":\"reset\"") {
                                (204, String::new())
                            } else {
                                (503, r#"{"error":{"code":"mail_unavailable","message":"暂时发不了验证码邮件"}}"#.to_owned())
                            }
                        } else if req.starts_with("POST /v1/auth/reset") {
                            if req.contains("\"code\":\"123456\"") {
                                // 改密码吊销全部旧登录
                                st.sessions += 1;
                                let s = format!("s{}", st.sessions);
                                st.valid = vec![s.clone()];
                                (200, format!(r#"{{"token":"{s}","user":{{"id":1,"email":"a@b.com","displayName":"番友"}}}}"#))
                            } else {
                                (400, r#"{"error":{"code":"invalid_code","message":"验证码不正确或已过期"}}"#.to_owned())
                            }
                        } else if req.starts_with("POST /v1/auth/register") {
                            (409, r#"{"error":{"code":"email_taken","message":"邮箱已注册"}}"#.to_owned())
                        } else if req.starts_with("POST /v1/danmaku/7/ep:1") {
                            if session.as_ref().is_some_and(|s| st.valid.contains(s)) {
                                (
                                    200,
                                    r#"{"time":3,"mode":1,"color":255,"text":"hi","source":"aninest","id":9,"user":"番友"}"#.to_owned(),
                                )
                            } else {
                                (401, r#"{"error":{"code":"session_invalid"}}"#.to_owned())
                            }
                        } else if req.starts_with("POST /v1/danmaku/7/ep:2") {
                            (403, r#"{"error":{"code":"daily_limit","message":"今天发的弹幕已达上限"}}"#.to_owned())
                        } else if req.starts_with("POST /v1/danmaku/7/ep:3") {
                            (409, r#"{"error":{"code":"client_id_reused"}}"#.to_owned())
                        } else if req.starts_with("POST /v1/danmaku/7/ep:4") {
                            (500, String::new())
                        } else if req.starts_with("POST /v1/ping") {
                            if session.as_ref().is_some_and(|s| !st.valid.contains(s)) {
                                (401, r#"{"error":{"code":"session_invalid"}}"#.to_owned())
                            } else {
                                (204, String::new())
                            }
                        } else if req.starts_with("POST /v1/auth/logout") {
                            (204, String::new())
                        } else if req.starts_with("GET /v1/danmaku/") && !session.as_ref().is_some_and(|s| st.valid.contains(s)) {
                            (401, r#"{"error":{"code":"session_invalid"}}"#.to_owned())
                        } else if req.starts_with("GET /v1/danmaku/7/ep:1?sort=13 ") {
                            (
                                200,
                                r#"{"status":"ok","comments":[{"time":1,"mode":1,"color":0,"text":"hi","source":"dandan"}]}"#.to_owned(),
                            )
                        } else if req.starts_with("GET /v1/danmaku/8/") {
                            // 跟随重定向的话会拿到上面那条 ok 的弹幕
                            extra = "location: /v1/danmaku/7/ep:1?sort=13\r\n".into();
                            (307, String::new())
                        } else {
                            (200, r#"{"status":"unmatched","comments":[]}"#.to_owned())
                        }
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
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

    fn comment() -> Comment {
        Comment {
            time: 3.0,
            mode: 1,
            color: 255,
            text: "hi".into(),
            source: Source::Local,
        }
    }

    fn needs_login(err: &AppError) -> bool {
        matches!(err, AppError::Validation { field, .. } if field == "cloudAccount")
    }

    fn key_of(err: &AppError) -> Option<&'static str> {
        match err {
            AppError::Validation { key, .. } => *key,
            AppError::Localized { key, .. } => Some(key),
            _ => None,
        }
    }

    /// 所有用到账号的场景放在一个测试里：本机账号记录与令牌缓存是进程内共享的
    #[tokio::test]
    async fn registers_once_and_recovers_from_revoked_token() {
        let tmp = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(tmp.path()).await;
        let state = fake_state("");
        let base = fake_cloud(state.clone()).await;
        let key = EpisodeKey::parse("ep:1").unwrap();

        // 未登录：看弹幕不发任何请求
        assert!(!signed_in(&host, &base).await);
        assert!(needs_login(&danmaku(&host, &base, 7, &key, Some(13.0)).await.unwrap_err()));
        assert_eq!(state.lock().unwrap().registered, 0, "未登录看弹幕连设备都不登记");

        // 账号：未登录要引导登录；服务端错误码带翻译键，服务端说明留作原文
        let err = send_danmaku(&host, &base, 7, &key, &comment()).await.unwrap_err();
        assert!(
            matches!(&err, AppError::Validation { field, .. } if field == "cloudAccount"),
            "未登录要引导登录"
        );
        assert!(status_at(&host, Some(&base)).await.login_guide, "没登录过：弹登录引导");
        assert!(!status_at(&host, None).await.login_guide);
        // 旧版登录过又退出：没有引导标记，只剩同步记录
        save(&host.db, sync::STATE_KEY, &json!({})).await.unwrap();
        assert!(!status_at(&host, Some(&base)).await.login_guide, "旧版登录过的不弹");
        remove(&host.db, sync::STATE_KEY).await.unwrap();
        let err = login_at(&host, &base, "a@b.com", "wrong").await.unwrap_err();
        assert_eq!(err.to_string(), "邮箱或密码不正确");
        assert_eq!(key_of(&err), Some("cloudInvalidCredentials"));
        let err = register_at(&host, &base, "a@b.com", "12345678", "番友", "123456").await.unwrap_err();
        assert_eq!(key_of(&err), Some("cloudEmailTaken"));
        let err = register_at(&host, &base, "a@b.com", "short", "番友", "123456").await.unwrap_err();
        assert_eq!(key_of(&err), Some("cloudPasswordLength"));
        let err = register_at(&host, &base, "a@b.com", "12345678", "   ", "123456").await.unwrap_err();
        assert_eq!(key_of(&err), Some("cloudNameLength"));
        let err = register_at(&host, &base, "a@b.com", "12345678", &"名".repeat(21), "123456").await.unwrap_err();
        assert_eq!(key_of(&err), Some("cloudNameLength"));

        assert_eq!(login_at(&host, &base, "a@b.com", "right").await.unwrap().display_name, "番友");
        assert_eq!(session(&host.db, &base).await.map(|s| s.user.email), Some("a@b.com".into()));
        let status = status_at(&host, Some(&base)).await;
        assert!(status.available && status.account.is_some() && !status.login_guide);
        assert!(!status_at(&host, None).await.available, "没接入云服务时不显示账号");
        let stored: String = sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'cloud_account'")
            .fetch_one(&host.db)
            .await
            .unwrap();
        if SESSION_IN_SECURE_STORE {
            assert!(!stored.contains("s1"), "令牌不进数据库：{stored}");
            assert_eq!(secret::load_cloud_session().as_deref(), Some("s1"));
        } else {
            assert!(stored.contains("s1"));
        }
        assert!(signed_in(&host, &base).await);
        let sent = send_danmaku(&host, &base, 7, &key, &comment()).await.unwrap();
        assert_eq!(sent.source, Source::Aninest);

        // 登录后看弹幕
        let CloudDanmaku::Comments(list) = danmaku(&host, &base, 7, &key, Some(13.0)).await.unwrap() else {
            panic!("应有弹幕")
        };
        assert_eq!((list.len(), list[0].source), (1, Source::Dandan));
        assert!(matches!(danmaku(&host, &base, 7, &key, None).await.unwrap(), CloudDanmaku::Unmatched));
        assert_eq!(state.lock().unwrap().registered, 1, "令牌存库复用，只登记一次");

        state.lock().unwrap().token = "revoked".into();
        assert!(matches!(danmaku(&host, &base, 7, &key, Some(13.0)).await.unwrap(), CloudDanmaku::Comments(_)));
        assert_eq!(state.lock().unwrap().registered, 2, "令牌失效后重新登记一次");

        // 不跟随重定向：3xx 按失败处理
        assert!(danmaku(&host, &base, 8, &key, None).await.is_err());

        // 发弹幕的限制：带翻译键的校验错误；未知错误码与 5xx 用兜底键
        for (ep, expected) in [("ep:2", "cloudDailyLimit"), ("ep:3", "cloudRequestFailed"), ("ep:4", "cloudServerError")] {
            let err = send_danmaku(&host, &base, 7, &EpisodeKey::parse(ep).unwrap(), &comment()).await.unwrap_err();
            assert_eq!(key_of(&err), Some(expected), "{ep}");
        }
        assert!(matches!(
            send_danmaku(&host, &base, 7, &EpisodeKey::parse("ep:4").unwrap(), &comment()).await,
            Err(AppError::Localized { code: "network", .. })
        ));

        // 服务端说旧令牌失效时，期间重新登录的新令牌不被清掉
        state.lock().unwrap().valid.clear();
        login_at(&host, &base, "a@b.com", "right").await.unwrap();
        assert!(!clear_session(&host.db, Some(&base), Some("s1")).await.unwrap());
        assert!(session(&host.db, &base).await.map(|s| s.user).is_some());

        // 服务端吊销了登录：心跳清掉本机账号；发弹幕时同样清掉并引导重新登录
        state.lock().unwrap().valid.clear();
        heartbeat(&host, &base).await;
        assert!(session(&host.db, &base).await.map(|s| s.user).is_none());
        if SESSION_IN_SECURE_STORE {
            assert_eq!(secret::load_cloud_session(), None, "安全存储里的令牌一并清掉");
        }
        login_at(&host, &base, "a@b.com", "right").await.unwrap();
        state.lock().unwrap().valid.clear();
        let err = send_danmaku(&host, &base, 7, &key, &comment()).await.unwrap_err();
        assert!(matches!(&err, AppError::Validation { field, .. } if field == "cloudAccount"));
        assert!(session(&host.db, &base).await.map(|s| s.user).is_none());

        // 看弹幕时发现登录被吊销：同样清掉本机账号
        login_at(&host, &base, "a@b.com", "right").await.unwrap();
        state.lock().unwrap().valid.clear();
        assert!(needs_login(&danmaku(&host, &base, 7, &key, Some(13.0)).await.unwrap_err()));
        assert!(session(&host.db, &base).await.is_none());

        // 本机有过期的云端副本时也一样：发现登录被吊销的那次就不再返回它
        login_at(&host, &base, "a@b.com", "right").await.unwrap();
        let stale = r#"{"status":"ok","comments":[{"time":1,"text":"hi","source":"dandan"}]}"#;
        sqlx::query("INSERT INTO danmaku_cache (key, body, fetched_at, viewed_at) VALUES ('cloud:7:ep:1', ?, 0, 0)")
            .bind(stale)
            .execute(&host.db)
            .await
            .unwrap();
        state.lock().unwrap().valid.clear();
        let got = crate::danmaku::remote(&host, Some(base.clone()), 7, &key).await;
        assert!(!matches!(got, Ok(crate::danmaku::Remote::Comments(_))), "登录失效后不返回本机旧副本");
        assert!(session(&host.db, &base).await.is_none());

        // 用验证码改密码：验证码不对、发不了信都有对应提示；改完换成新登录
        login_at(&host, &base, "a@b.com", "right").await.unwrap();
        let old = session(&host.db, &base).await.unwrap().token;
        send_code_at(&host, &base, "a@b.com", CodePurpose::Reset).await.unwrap();
        let err = send_code_at(&host, &base, "a@b.com", CodePurpose::Register).await.unwrap_err();
        assert_eq!(key_of(&err), Some("cloudMailUnavailable"));
        let err = reset_password_at(&host, &base, "a@b.com", "000000", "new password").await.unwrap_err();
        assert_eq!(key_of(&err), Some("cloudInvalidCode"));
        let err = reset_password_at(&host, &base, "a@b.com", "123456", "short").await.unwrap_err();
        assert_eq!(key_of(&err), Some("cloudPasswordLength"));
        assert_eq!(session(&host.db, &base).await.unwrap().token, old, "没改成时登录不变");
        reset_password_at(&host, &base, "a@b.com", " 123456 ", "new password").await.unwrap();
        let new = session(&host.db, &base).await.unwrap().token;
        assert!(new != old && state.lock().unwrap().valid == [new]);

        login_at(&host, &base, "a@b.com", "right").await.unwrap();
        logout_at(&host, Some(&base)).await.unwrap();
        assert!(session(&host.db, &base).await.map(|s| s.user).is_none());
        assert!(!status_at(&host, Some(&base)).await.login_guide, "登录过的退出后不再弹引导");
        if SESSION_IN_SECURE_STORE {
            assert_eq!(secret::load_cloud_session(), None, "退出时清掉安全存储里的令牌");

            // 旧版本明文存在库里的令牌：读取时迁到安全存储，并从库里去掉
            let legacy = json!({ "baseUrl": base, "token": "legacy", "user": { "email": "a@b.com", "displayName": "番友" } });
            save(&host.db, ACCOUNT_KEY, &legacy).await.unwrap();
            assert!(session(&host.db, &base).await.map(|s| s.user).is_some());
            let stored: String = sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'cloud_account'")
                .fetch_one(&host.db)
                .await
                .unwrap();
            assert!(!stored.contains("legacy") && stored.contains("a@b.com"), "{stored}");
            assert_eq!(secret::load_cloud_session().as_deref(), Some("legacy"));
            logout_at(&host, Some(&base)).await.unwrap();
        }

        // 换了云服务地址：旧令牌不带过去，要重新登录
        login_at(&host, &base, "a@b.com", "right").await.unwrap();
        let other_state = fake_state("");
        let other = fake_cloud(other_state.clone()).await;
        assert!(needs_login(&danmaku(&host, &other, 7, &key, Some(13.0)).await.unwrap_err()));
        assert_eq!(other_state.lock().unwrap().registered, 0);
        let user = || AccountView {
            email: "a@b.com".into(),
            display_name: "番友".into(),
        };

        // 登记被限流：退避期内不再请求，直接按网络错误降级
        let limited = fake_state("429");
        let throttled = fake_cloud(limited.clone()).await;
        save_session(&host.db, &throttled, "s".into(), user()).await.unwrap();
        assert!(danmaku(&host, &throttled, 7, &key, None).await.is_err());
        assert!(matches!(danmaku(&host, &throttled, 7, &key, None).await, Err(AppError::Network(_))));
        assert_eq!(limited.lock().unwrap().registered, 1, "退避期内不重复登记");

        // 云服务不可达：立即返回错误，由调用方降级
        let started = std::time::Instant::now();
        save_session(&host.db, "http://127.0.0.1:9", "s".into(), user()).await.unwrap();
        assert!(matches!(danmaku(&host, "http://127.0.0.1:9", 7, &key, None).await, Err(AppError::Network(_))));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn register_backoff_doubles_up_to_cap() {
        assert_eq!(register_delay(1), Duration::from_secs(10));
        assert_eq!(register_delay(2), Duration::from_secs(20));
        assert_eq!(register_delay(5), Duration::from_secs(160));
        assert_eq!(register_delay(6), REGISTER_BACKOFF_MAX);
        assert_eq!(register_delay(u32::MAX), REGISTER_BACKOFF_MAX);
    }
}
