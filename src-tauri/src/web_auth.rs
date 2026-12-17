//! 网页版访问控制：访问密码（在网页上设置，哈希存库）、会话 Cookie、登录失败限速、媒体链接签名。
//!
//! - 没有设置任何密码时进入「待设置」状态：除登录相关接口与健康检查外，接口都返回 401，网页引导用户先设置密码
//! - `ANINEST_AUTH=off`：关闭访问控制（已由反向代理等负责鉴权时使用）
//! - 旧版的 `ANINEST_PASSWORD` 已停用：还没有网页密码时启动会把它导入一次，之后忽略
//! - 会话在服务器单独存储，媒体链接使用 HMAC 签名。修改密码后两者均失效。

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use sqlx::SqlitePool;

use crate::core::{AppError, AppResult};

/// 已停用的旧环境变量：只在首次启动时导入为网页密码
pub const LEGACY_PASSWORD_ENV: &str = "ANINEST_PASSWORD";
pub const AUTH_ENV: &str = "ANINEST_AUTH";
pub const COOKIE: &str = "aninest_session";
/// 会话有效期
pub const SESSION_SECS: i64 = 30 * 24 * 3600;
/// 外部播放器链接有效期
pub const MEDIA_LINK_SECS: i64 = 7 * 24 * 3600;
pub const MIN_PASSWORD_LEN: usize = 6;
const PBKDF2_ROUNDS: u32 = 120_000;
/// 一个 IP 在窗口内允许的失败次数，超过后锁定
const MAX_FAILURES: u32 = 5;
const FAILURE_WINDOW: Duration = Duration::from_secs(15 * 60);
const LOCKOUT: Duration = Duration::from_secs(15 * 60);

const KEY_SECRET: &str = "web.secret";
const KEY_PASSWORD: &str = "web.password";

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// 密码在网页上设置（哈希存库）
    Stored,
    /// 还没有设置密码
    Setup,
    /// 访问控制已关闭
    Off,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredPassword {
    salt: String,
    hash: String,
    rounds: u32,
    /// 每次修改加一，旧会话与旧媒体链接随之失效
    generation: u64,
}

enum Source {
    Off,
    Db(Option<StoredPassword>),
}

pub struct Auth {
    db: SqlitePool,
    secret: Vec<u8>,
    source: tokio::sync::RwLock<Source>,
    failures: Mutex<HashMap<IpAddr, Failures>>,
}

#[derive(Clone, Copy)]
struct Failures {
    count: u32,
    since: Instant,
    locked_until: Option<Instant>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn random_bytes(n: usize) -> AppResult<Vec<u8>> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).map_err(|e| AppError::Platform(format!("无法生成随机数：{e}")))?;
    Ok(buf)
}

/// PBKDF2-HMAC-SHA256，输出 32 字节（单块）
fn pbkdf2(password: &[u8], salt: &[u8], rounds: u32) -> [u8; 32] {
    let mac = HmacSha256::new_from_slice(password).expect("HMAC 接受任意长度的密钥");
    let mut u = {
        let mut m = mac.clone();
        m.update(salt);
        m.update(&1u32.to_be_bytes());
        m.finalize().into_bytes()
    };
    let mut out = [0u8; 32];
    out.copy_from_slice(&u);
    for _ in 1..rounds {
        let mut m = mac.clone();
        m.update(&u);
        u = m.finalize().into_bytes();
        for (o, x) in out.iter_mut().zip(u.iter()) {
            *o ^= x;
        }
    }
    out
}

fn hash_password(password: &str, generation: u64) -> AppResult<StoredPassword> {
    let salt = random_bytes(16)?;
    Ok(StoredPassword {
        hash: hex(&pbkdf2(password.as_bytes(), &salt, PBKDF2_ROUNDS)),
        salt: hex(&salt),
        rounds: PBKDF2_ROUNDS,
        generation,
    })
}

fn verify_stored(stored: &StoredPassword, password: &str) -> bool {
    let (Some(salt), Some(hash)) = (unhex(&stored.salt), unhex(&stored.hash)) else {
        return false;
    };
    constant_time_eq(&pbkdf2(password.as_bytes(), &salt, stored.rounds.max(1)), &hash)
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

impl Auth {
    /// 读取（或首次生成）签名密钥与访问密码
    pub async fn load(db: SqlitePool) -> AppResult<Self> {
        let secret = match get(&db, KEY_SECRET).await?.and_then(|s| unhex(&s)).filter(|s| s.len() >= 32) {
            Some(s) => s,
            None => {
                let s = random_bytes(32)?;
                put(&db, KEY_SECRET, &hex(&s)).await?;
                s
            }
        };
        let off = std::env::var(AUTH_ENV).is_ok_and(|v| v.eq_ignore_ascii_case("off"));
        let source = if off {
            Source::Off
        } else {
            let stored: Option<StoredPassword> = get(&db, KEY_PASSWORD).await?.and_then(|raw| serde_json::from_str(&raw).ok());
            Source::Db(match (stored, std::env::var(LEGACY_PASSWORD_ENV).ok().filter(|p| !p.is_empty())) {
                // 旧密码不足新的最短长度也照样导入：不能因此退回「谁先打开谁设置密码」
                (None, Some(pw)) => {
                    let s = hash_password(&pw, 1)?;
                    put(&db, KEY_PASSWORD, &serde_json::to_string(&s)?).await?;
                    tracing::warn!("{LEGACY_PASSWORD_ENV} 已停用：已导入为网页访问密码，之后请在设置页修改，并从 .env / compose 里删除该变量");
                    Some(s)
                }
                (stored, legacy) => {
                    if legacy.is_some() {
                        tracing::warn!("{LEGACY_PASSWORD_ENV} 已停用并被忽略，访问密码请在网页设置页修改");
                    }
                    stored
                }
            })
        };
        Ok(Self {
            db,
            secret,
            source: tokio::sync::RwLock::new(source),
            failures: Mutex::new(HashMap::new()),
        })
    }

    pub async fn mode(&self) -> Mode {
        match &*self.source.read().await {
            Source::Off => Mode::Off,
            Source::Db(Some(_)) => Mode::Stored,
            Source::Db(None) => Mode::Setup,
        }
    }

    /// 签名里带上的「密码版本」：修改密码后旧签名失效
    async fn generation(&self) -> String {
        match &*self.source.read().await {
            Source::Off => "off".into(),
            Source::Db(Some(s)) => s.generation.to_string(),
            Source::Db(None) => "setup".into(),
        }
    }

    fn sign(&self, parts: &[&str]) -> String {
        let mut mac = HmacSha256::new_from_slice(&self.secret).expect("HMAC 接受任意长度的密钥");
        for p in parts {
            mac.update(p.as_bytes());
            mac.update(b"|");
        }
        hex(&mac.finalize().into_bytes()[..20])
    }

    pub async fn login(&self, password: &str) -> AppResult<Option<String>> {
        let stored = match &*self.source.read().await {
            Source::Db(Some(stored)) => stored.clone(),
            _ => return Ok(None),
        };
        let pw = password.to_owned();
        let generation = stored.generation;
        let ok = tokio::task::spawn_blocking(move || verify_stored(&stored, &pw))
            .await
            .map_err(|e| AppError::Platform(e.to_string()))?;
        if !ok {
            return Ok(None);
        }
        // 确认验证期间密码没有被修改
        let current_gen = match &*self.source.read().await {
            Source::Db(Some(s)) => Some(s.generation),
            _ => None,
        };
        if current_gen != Some(generation) {
            return Ok(None);
        }
        self.store_session(generation).await.map(Some)
    }

    pub async fn issue_session(&self) -> AppResult<String> {
        let source = self.source.read().await;
        match &*source {
            Source::Db(Some(stored)) => self.store_session(stored.generation).await,
            _ => Err(AppError::conflict_t("authNotSet", "尚未设置访问密码")),
        }
    }

    async fn store_session(&self, generation: u64) -> AppResult<String> {
        let token = hex(&random_bytes(32)?);
        let token_hash = self.sign(&["session", &token]);
        let now = now_secs();
        let mut tx = self.db.begin().await?;
        sqlx::query("DELETE FROM web_session WHERE expires_at <= ? OR generation <> ?")
            .bind(now)
            .bind(generation as i64)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO web_session (token_hash, expires_at, generation) VALUES (?, ?, ?)")
            .bind(token_hash)
            .bind(now + SESSION_SECS)
            .bind(generation as i64)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(token)
    }

    pub async fn check_session(&self, token: &str) -> bool {
        if token.len() != 64 {
            return false;
        }
        let source = self.source.read().await;
        let Source::Db(Some(stored)) = &*source else { return false };
        sqlx::query_scalar::<_, i64>("SELECT 1 FROM web_session WHERE token_hash = ? AND expires_at > ? AND generation = ?")
            .bind(self.sign(&["session", token]))
            .bind(now_secs())
            .bind(stored.generation as i64)
            .fetch_optional(&self.db)
            .await
            .is_ok_and(|row| row.is_some())
    }

    pub async fn revoke_session(&self, token: &str) -> AppResult<()> {
        if token.len() == 64 {
            sqlx::query("DELETE FROM web_session WHERE token_hash = ?")
                .bind(self.sign(&["session", token]))
                .execute(&self.db)
                .await?;
        }
        Ok(())
    }

    /// 外部播放器用的媒体链接令牌
    pub async fn media_token(&self, id: i64) -> String {
        let exp = (now_secs() + MEDIA_LINK_SECS).to_string();
        let sig = self.sign(&["media", &id.to_string(), &exp, &self.generation().await]);
        format!("{exp}.{sig}")
    }

    pub async fn check_media_token(&self, id: i64, token: &str) -> bool {
        let Some((exp, sig)) = token.split_once('.') else { return false };
        let Ok(exp_n) = exp.parse::<i64>() else { return false };
        exp_n > now_secs() && constant_time_eq(sig.as_bytes(), self.sign(&["media", &id.to_string(), exp, &self.generation().await]).as_bytes())
    }

    /// 首次设置密码（只在待设置状态可用）
    pub async fn setup(&self, password: &str) -> AppResult<()> {
        check_strength(password)?;
        if !matches!(&*self.source.read().await, Source::Db(None)) {
            return Err(AppError::conflict_t("authAlreadySet", "访问密码已设置，请登录"));
        }
        let pw = password.to_owned();
        let stored = tokio::task::spawn_blocking(move || hash_password(&pw, 1))
            .await
            .map_err(|e| AppError::Platform(e.to_string()))??;
        let mut source = self.source.write().await;
        if !matches!(&*source, Source::Db(None)) {
            return Err(AppError::conflict_t("authAlreadySet", "访问密码已设置，请登录"));
        }
        put(&self.db, KEY_PASSWORD, &serde_json::to_string(&stored)?).await?;
        *source = Source::Db(Some(stored));
        Ok(())
    }

    /// 修改访问密码
    pub async fn change(&self, current: &str, next: &str) -> AppResult<()> {
        check_strength(next)?;
        let old = match &*self.source.read().await {
            Source::Db(Some(old)) => old.clone(),
            _ => return Err(AppError::conflict_t("authNotSet", "尚未设置访问密码")),
        };
        let old_gen = old.generation;
        let cur = current.to_owned();
        let nxt = next.to_owned();
        let stored = tokio::task::spawn_blocking(move || -> AppResult<StoredPassword> {
            if !verify_stored(&old, &cur) {
                return Err(AppError::validation_t("current", "authWrongPassword", &[], "当前密码不正确"));
            }
            hash_password(&nxt, old.generation + 1)
        })
        .await
        .map_err(|e| AppError::Platform(e.to_string()))??;
        let mut source = self.source.write().await;
        match &*source {
            Source::Db(Some(now)) if now.generation == old_gen => {}
            Source::Db(Some(_)) => return Err(AppError::conflict_t("authPasswordChanged", "访问密码刚刚已被修改，请重试")),
            _ => return Err(AppError::conflict_t("authNotSet", "尚未设置访问密码")),
        }
        put(&self.db, KEY_PASSWORD, &serde_json::to_string(&stored)?).await?;
        *source = Source::Db(Some(stored));
        Ok(())
    }

    /// 该 IP 被锁定时返回剩余秒数
    pub fn locked(&self, ip: IpAddr) -> Option<u64> {
        let map = self.failures.lock().ok()?;
        let until = map.get(&ip)?.locked_until?;
        let left = until.checked_duration_since(Instant::now())?;
        Some(left.as_secs().max(1))
    }

    pub fn record_failure(&self, ip: IpAddr) {
        let Ok(mut map) = self.failures.lock() else { return };
        let now = Instant::now();
        // 定期清理过期记录，防止被大量 IP 撑大
        if map.len() > 1024 {
            map.retain(|_, f| now.duration_since(f.since) < FAILURE_WINDOW || f.locked_until.is_some_and(|u| u > now));
        }
        let f = map.entry(ip).or_insert(Failures {
            count: 0,
            since: now,
            locked_until: None,
        });
        if now.duration_since(f.since) > FAILURE_WINDOW || f.locked_until.is_some_and(|u| u <= now) {
            *f = Failures {
                count: 0,
                since: now,
                locked_until: None,
            };
        }
        f.count += 1;
        if f.count >= MAX_FAILURES {
            f.locked_until = Some(now + LOCKOUT);
            tracing::warn!(%ip, "登录失败次数过多，暂时锁定");
        }
    }

    pub fn record_success(&self, ip: IpAddr) {
        if let Ok(mut map) = self.failures.lock() {
            map.remove(&ip);
        }
    }
}

fn check_strength(password: &str) -> AppResult<()> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Err(AppError::validation_t(
            "password",
            "authTooShort",
            &[("min", MIN_PASSWORD_LEN.to_string())],
            format!("密码至少 {MIN_PASSWORD_LEN} 位"),
        ));
    }
    Ok(())
}

async fn get(db: &SqlitePool, key: &str) -> AppResult<Option<String>> {
    Ok(sqlx::query_as::<_, (String,)>("SELECT value FROM app_settings WHERE key = ?")
        .bind(key)
        .fetch_optional(db)
        .await?
        .map(|(v,)| v))
}

async fn put(db: &SqlitePool, key: &str, value: &str) -> AppResult<()> {
    sqlx::query("INSERT INTO app_settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(key)
        .bind(value)
        .execute(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn auth() -> (tempfile::TempDir, Auth) {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("a.db")).await.unwrap();
        let auth = Auth {
            secret: random_bytes(32).unwrap(),
            db,
            source: tokio::sync::RwLock::new(Source::Db(None)),
            failures: Mutex::new(HashMap::new()),
        };
        (tmp, auth)
    }

    #[test]
    fn pbkdf2_matches_rfc7914_vector() {
        // RFC 7914 §11：PBKDF2-HMAC-SHA256 (P="passwd", S="salt", c=1) 的前 32 字节
        assert_eq!(
            hex(&pbkdf2(b"passwd", b"salt", 1)),
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc"
        );
    }

    #[tokio::test]
    async fn setup_login_change_and_tokens() {
        let (_tmp, auth) = auth().await;
        assert_eq!(auth.mode().await, Mode::Setup);
        assert!(auth.login("").await.unwrap().is_none());
        assert!(auth.setup("123").await.is_err());
        auth.setup("secret-1").await.unwrap();
        assert_eq!(auth.mode().await, Mode::Stored);
        assert!(auth.setup("again-1").await.is_err());
        assert!(auth.login("secret-1").await.unwrap().is_some());
        assert!(auth.login("secret-2").await.unwrap().is_none());

        let session = auth.issue_session().await.unwrap();
        assert!(auth.check_session(&session).await);
        assert!(!auth.check_session("1.abc").await);
        let second = auth.issue_session().await.unwrap();
        assert_ne!(session, second);
        auth.revoke_session(&second).await.unwrap();
        assert!(!auth.check_session(&second).await);
        assert!(auth.check_session(&session).await);
        let media = auth.media_token(5).await;
        assert!(auth.check_media_token(5, &media).await);
        assert!(!auth.check_media_token(6, &media).await);

        assert!(auth.change("wrong", "secret-2").await.is_err());
        auth.change("secret-1", "secret-2").await.unwrap();
        assert!(auth.login("secret-2").await.unwrap().is_some());
        // 改密码后旧会话与旧链接失效
        assert!(!auth.check_session(&session).await);
        assert!(!auth.check_media_token(5, &media).await);

        // 重新读取后密码仍在
        let reloaded = Auth::load(auth.db.clone()).await.unwrap();
        if std::env::var(AUTH_ENV).is_err() {
            assert_eq!(reloaded.mode().await, Mode::Stored);
            assert!(reloaded.login("secret-2").await.unwrap().is_some());
        }
    }

    #[test]
    fn locks_after_repeated_failures() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let (_tmp, auth) = rt.block_on(auth());
        let ip: IpAddr = "10.0.0.2".parse().unwrap();
        let other: IpAddr = "10.0.0.3".parse().unwrap();
        for _ in 0..MAX_FAILURES - 1 {
            auth.record_failure(ip);
        }
        assert!(auth.locked(ip).is_none());
        auth.record_failure(ip);
        assert!(auth.locked(ip).is_some());
        assert!(auth.locked(other).is_none());
        auth.record_success(ip);
        assert!(auth.locked(ip).is_none());
    }
}
