//! 远程客户端引擎：负责与 Docker / NAS 服务端（`aninest-server`）通信。
//!
//! - 所有业务 API 经 `POST /api/invoke/{cmd}` 转发，严格校验证书（rustls），不绕过 HTTPS 安全检查。
//! - 复用服务端既有会话 Cookie（`aninest_session`）认证机制，令牌持久化在系统钥匙串（`remote:<profile_id>:session`）。
//! - `sse.rs` 维护后台 SSE 长连接并桥接为 Tauri 事件，断线自动退避重连。
//! - `media_proxy.rs` 在 `127.0.0.1` 提供轻量流式媒体代理，供播放页读取远程视频、HLS、字幕与字体。

pub mod media_proxy;
pub mod sse;

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, RwLock};

use crate::config::secret;
use crate::core::mode::{RemoteProfile, normalize_server_url};
use crate::core::{AppError, AppResult};

pub const EVENT_REMOTE_CONNECTION_CHANGED: &str = "remote-connection-changed";
pub const EVENT_REMOTE_AUTH_REQUIRED: &str = "remote-auth-required";
pub const EVENT_REMOTE_RECONNECTED: &str = "remote-reconnected";

const COOKIE_NAME: &str = "aninest_session";
const SUPPORTED_API_VERSION: u32 = 1;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const API_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected { server_version: String },
    SetupRequired { server_version: String },
    AuthRequired { server_version: String },
    Incompatible { server_version: String, message: String },
    Error { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub mode: String,
    pub authenticated: bool,
    pub min_length: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub url: String,
    pub server_version: Option<String>,
    pub api_version: Option<u32>,
    pub compatible: bool,
    pub auth_mode: Option<String>,
    pub authenticated: bool,
    pub min_password_length: Option<usize>,
    pub latency_ms: u64,
    pub error: Option<String>,
}

struct Inner {
    profile: Option<RemoteProfile>,
    session: Option<String>,
    state: ConnectionState,
    server_version: Option<String>,
}

type EmitFn = Arc<dyn Fn(&str) + Send + Sync>;

pub struct RemoteClient {
    api_http: reqwest::Client,
    stream_http: reqwest::Client,
    inner: RwLock<Inner>,
    /// 认证完成或切换配置后唤醒 SSE 循环立即重连
    reconnect_notify: Notify,
    emit: EmitFn,
}

impl RemoteClient {
    pub fn new(profile: Option<RemoteProfile>, emit: impl Fn(&str) + Send + Sync + 'static) -> AppResult<Self> {
        let api_http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(API_TIMEOUT)
            .user_agent(format!("AniNest-Desktop/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| AppError::Platform(format!("初始化远程 HTTP 客户端失败：{e}")))?;
        let stream_http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .user_agent(format!("AniNest-Desktop/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| AppError::Platform(format!("初始化远程流式客户端失败：{e}")))?;
        let session = profile.as_ref().and_then(|p| secret::load_remote_session(&p.id));
        let initial_state = if profile.is_some() {
            ConnectionState::Connecting
        } else {
            ConnectionState::Disconnected
        };
        Ok(Self {
            api_http,
            stream_http,
            inner: RwLock::new(Inner {
                profile,
                session,
                state: initial_state,
                server_version: None,
            }),
            reconnect_notify: Notify::new(),
            emit: Arc::new(emit),
        })
    }

    pub fn api_http(&self) -> &reqwest::Client {
        &self.api_http
    }

    pub fn stream_http(&self) -> &reqwest::Client {
        &self.stream_http
    }

    pub fn notify_reconnect(&self) {
        self.reconnect_notify.notify_one();
    }

    pub async fn wait_reconnect(&self) {
        self.reconnect_notify.notified().await;
    }

    pub async fn state(&self) -> ConnectionState {
        self.inner.read().await.state.clone()
    }

    pub async fn server_version(&self) -> Option<String> {
        self.inner.read().await.server_version.clone()
    }

    pub async fn active_profile(&self) -> Option<RemoteProfile> {
        self.inner.read().await.profile.clone()
    }

    /// 切换当前活跃连接配置（仅内存与钥匙串，配置文件由调用方落盘）
    pub async fn set_profile(&self, profile: Option<RemoteProfile>) {
        let session = profile.as_ref().and_then(|p| secret::load_remote_session(&p.id));
        {
            let mut g = self.inner.write().await;
            g.state = if profile.is_some() {
                ConnectionState::Connecting
            } else {
                ConnectionState::Disconnected
            };
            g.profile = profile;
            g.session = session;
            g.server_version = None;
        }
        self.emit(EVENT_REMOTE_CONNECTION_CHANGED);
        self.reconnect_notify.notify_one();
    }

    pub async fn base_and_cookie(&self) -> AppResult<(String, Option<String>)> {
        let g = self.inner.read().await;
        let profile = g
            .profile
            .as_ref()
            .ok_or_else(|| AppError::conflict_t("remoteNotConfigured", "尚未配置远程服务端"))?;
        Ok((profile.url.clone(), g.session.clone()))
    }

    pub(crate) fn emit(&self, event: &str) {
        (self.emit)(event);
    }

    async fn set_state(&self, next: ConnectionState) {
        let changed = {
            let mut g = self.inner.write().await;
            if g.state == next {
                false
            } else {
                if let ConnectionState::Connected { server_version }
                | ConnectionState::AuthRequired { server_version }
                | ConnectionState::SetupRequired { server_version }
                | ConnectionState::Incompatible { server_version, .. } = &next
                {
                    g.server_version = Some(server_version.clone());
                }
                g.state = next;
                true
            }
        };
        if changed {
            self.emit(EVENT_REMOTE_CONNECTION_CHANGED);
        }
    }

    /// 探测任意远程服务端地址：连通性、服务端版本、API 兼容性与认证状态
    pub async fn test_connection(&self, raw_url: &str, profile_id: Option<&str>) -> ConnectionTestResult {
        let started = Instant::now();
        let url = match normalize_server_url(raw_url) {
            Ok(u) => u,
            Err(e) => {
                return ConnectionTestResult {
                    ok: false,
                    url: raw_url.trim().to_owned(),
                    server_version: None,
                    api_version: None,
                    compatible: false,
                    auth_mode: None,
                    authenticated: false,
                    min_password_length: None,
                    latency_ms: started.elapsed().as_millis() as u64,
                    error: Some(e.to_string()),
                };
            }
        };
        let session = profile_id.and_then(secret::load_remote_session);
        let health_url = format!("{url}/api/health");
        let health_res = match self.api_http.get(&health_url).send().await {
            Ok(r) => r,
            Err(e) => {
                return ConnectionTestResult {
                    ok: false,
                    url,
                    server_version: None,
                    api_version: None,
                    compatible: false,
                    auth_mode: None,
                    authenticated: false,
                    min_password_length: None,
                    latency_ms: started.elapsed().as_millis() as u64,
                    error: Some(describe_reqwest_error(&e)),
                };
            }
        };
        let status_code = health_res.status();
        let health_json: Value = match health_res.json().await {
            Ok(v) => v,
            Err(_) => {
                return ConnectionTestResult {
                    ok: false,
                    url,
                    server_version: None,
                    api_version: None,
                    compatible: false,
                    auth_mode: None,
                    authenticated: false,
                    min_password_length: None,
                    latency_ms: started.elapsed().as_millis() as u64,
                    error: Some(format!("目标地址不是有效的 AniNest 服务端（HTTP {}）", status_code.as_u16())),
                };
            }
        };

        let server_version = health_json.get("version").and_then(Value::as_str).map(str::to_owned);
        let api_version = health_json.get("apiVersion").and_then(Value::as_u64).map(|v| v as u32);
        let looks_like_aninest =
            health_json.get("appName").and_then(Value::as_str) == Some("AniNest") || (server_version.is_some() && health_json.get("database").is_some());
        if !looks_like_aninest {
            return ConnectionTestResult {
                ok: false,
                url,
                server_version,
                api_version,
                compatible: false,
                auth_mode: None,
                authenticated: false,
                min_password_length: None,
                latency_ms: started.elapsed().as_millis() as u64,
                error: Some("目标地址返回的健康检查格式不匹配，不是 AniNest 服务端".into()),
            };
        }
        if let Some(v) = api_version
            && v > SUPPORTED_API_VERSION
        {
            return ConnectionTestResult {
                ok: false,
                url,
                server_version,
                api_version: Some(v),
                compatible: false,
                auth_mode: None,
                authenticated: false,
                min_password_length: None,
                latency_ms: started.elapsed().as_millis() as u64,
                error: Some(format!(
                    "服务端 API 版本（v{v}）高于当前客户端支持范围（v{SUPPORTED_API_VERSION}），请更新桌面客户端"
                )),
            };
        }

        // 检查认证状态
        let mut req = self.api_http.get(format!("{url}/api/auth/status"));
        if let Some(tok) = &session {
            req = req.header(reqwest::header::COOKIE, format!("{COOKIE_NAME}={tok}"));
        }
        match req.send().await {
            Ok(r) if r.status().is_success() => match r.json::<AuthStatus>().await {
                Ok(auth) => ConnectionTestResult {
                    ok: true,
                    url,
                    server_version,
                    api_version,
                    compatible: true,
                    auth_mode: Some(auth.mode),
                    authenticated: auth.authenticated,
                    min_password_length: Some(auth.min_length),
                    latency_ms: started.elapsed().as_millis() as u64,
                    error: None,
                },
                Err(_) => ConnectionTestResult {
                    ok: false,
                    url,
                    server_version,
                    api_version,
                    compatible: false,
                    auth_mode: None,
                    authenticated: false,
                    min_password_length: None,
                    latency_ms: started.elapsed().as_millis() as u64,
                    error: Some("服务端认证接口格式不兼容，请升级 Docker 服务端版本".into()),
                },
            },
            Ok(r) => ConnectionTestResult {
                ok: false,
                url,
                server_version,
                api_version,
                compatible: false,
                auth_mode: None,
                authenticated: false,
                min_password_length: None,
                latency_ms: started.elapsed().as_millis() as u64,
                error: Some(format!("无法读取服务端认证状态（HTTP {}）", r.status().as_u16())),
            },
            Err(e) => ConnectionTestResult {
                ok: false,
                url,
                server_version,
                api_version,
                compatible: false,
                auth_mode: None,
                authenticated: false,
                min_password_length: None,
                latency_ms: started.elapsed().as_millis() as u64,
                error: Some(describe_reqwest_error(&e)),
            },
        }
    }

    /// 检查当前活跃连接的连通性、兼容性与认证状态，并刷新状态机；不唤醒 SSE 重连（供 SSE 循环内部调用）
    pub(crate) async fn probe_active_without_notify(&self) -> AppResult<ConnectionTestResult> {
        let Some(profile) = self.active_profile().await else {
            self.set_state(ConnectionState::Disconnected).await;
            return Err(AppError::conflict_t("remoteNotConfigured", "尚未配置远程服务端"));
        };
        let res = self.test_connection(&profile.url, Some(&profile.id)).await;
        if !res.ok {
            if !res.compatible && res.server_version.is_some() {
                self.set_state(ConnectionState::Incompatible {
                    server_version: res.server_version.clone().unwrap_or_default(),
                    message: res.error.clone().unwrap_or_else(|| "服务端版本不兼容".into()),
                })
                .await;
            } else {
                self.set_state(ConnectionState::Error {
                    message: res.error.clone().unwrap_or_else(|| "无法连接远程服务端".into()),
                })
                .await;
            }
            return Ok(res);
        }
        let ver = res.server_version.clone().unwrap_or_default();
        let next = if res.authenticated {
            ConnectionState::Connected { server_version: ver }
        } else if res.auth_mode.as_deref() == Some("setup") {
            ConnectionState::SetupRequired { server_version: ver }
        } else {
            ConnectionState::AuthRequired { server_version: ver }
        };
        self.set_state(next).await;
        Ok(res)
    }

    /// 检查当前活跃连接的连通性、兼容性与认证状态，并刷新状态机（认证有效时唤醒 SSE 重连）
    pub async fn probe_active(&self) -> AppResult<ConnectionTestResult> {
        let res = self.probe_active_without_notify().await?;
        if res.ok && res.authenticated {
            self.notify_reconnect();
        }
        Ok(res)
    }

    pub async fn auth_status(&self) -> AppResult<AuthStatus> {
        let (base, session) = self.base_and_cookie().await?;
        let mut req = self.api_http.get(format!("{base}/api/auth/status"));
        if let Some(tok) = session {
            req = req.header(reqwest::header::COOKIE, format!("{COOKIE_NAME}={tok}"));
        }
        let res = req.send().await.map_err(|e| AppError::Network(describe_reqwest_error(&e)))?;
        if !res.status().is_success() {
            return Err(AppError::Network(format!("获取认证状态失败（HTTP {}）", res.status().as_u16())));
        }
        let status: AuthStatus = res.json().await.map_err(|e| AppError::Network(format!("解析认证状态失败：{e}")))?;
        let ver = self.server_version().await.unwrap_or_default();
        if status.authenticated {
            self.set_state(ConnectionState::Connected { server_version: ver }).await;
        } else if status.mode == "setup" {
            self.set_state(ConnectionState::SetupRequired { server_version: ver }).await;
        } else {
            self.set_state(ConnectionState::AuthRequired { server_version: ver }).await;
        }
        Ok(status)
    }

    pub async fn auth_setup(&self, password: &str) -> AppResult<()> {
        self.auth_post("/api/auth/setup", json!({ "password": password }), false).await
    }

    pub async fn auth_login(&self, password: &str) -> AppResult<()> {
        self.auth_post("/api/auth/login", json!({ "password": password }), false).await
    }

    pub async fn auth_change_password(&self, current: &str, password: &str) -> AppResult<()> {
        self.auth_post("/api/auth/password", json!({ "current": current, "password": password }), true)
            .await
    }

    pub async fn auth_logout(&self) -> AppResult<()> {
        let (base, session, cleared) = {
            let mut g = self.inner.write().await;
            let profile = g
                .profile
                .as_ref()
                .ok_or_else(|| AppError::conflict_t("remoteNotConfigured", "尚未配置远程服务端"))?;
            let base = profile.url.clone();
            let cleared = secret::store_remote_session(&profile.id, None);
            let session = g.session.take();
            g.state = ConnectionState::AuthRequired {
                server_version: g.server_version.clone().unwrap_or_default(),
            };
            (base, session, cleared)
        };
        self.emit(EVENT_REMOTE_AUTH_REQUIRED);
        self.notify_reconnect();
        let Some(tok) = session else { return cleared };
        let response = self
            .api_http
            .post(format!("{base}/api/auth/logout"))
            .header(reqwest::header::COOKIE, format!("{COOKIE_NAME}={tok}"))
            .json(&json!({}))
            .send()
            .await;
        cleared?;
        if !response.is_ok_and(|res| res.status().is_success()) {
            return Err(AppError::conflict_t("remoteLogoutUnconfirmed", "已退出此客户端，未能确认远程服务器已撤销会话"));
        }
        Ok(())
    }

    async fn auth_post(&self, path: &str, body: Value, send_cookie: bool) -> AppResult<()> {
        let (base, session) = self.base_and_cookie().await?;
        let mut req = self.api_http.post(format!("{base}{path}")).json(&body);
        if send_cookie && let Some(tok) = session {
            req = req.header(reqwest::header::COOKIE, format!("{COOKIE_NAME}={tok}"));
        }
        let res = req.send().await.map_err(|e| AppError::Network(describe_reqwest_error(&e)))?;
        let status = res.status();
        let new_cookie = extract_session_cookie(res.headers());
        let data: Option<Value> = res.json().await.ok();
        if !status.is_success() {
            return Err(parse_remote_error(status, data));
        }
        if let Some(tok) = new_cookie {
            self.save_session(tok).await?;
        }
        let ver = self.server_version().await.unwrap_or_default();
        self.set_state(ConnectionState::Connected { server_version: ver }).await;
        self.notify_reconnect();
        Ok(())
    }

    async fn save_session(&self, token: String) -> AppResult<()> {
        let profile_id = {
            let mut g = self.inner.write().await;
            g.session = Some(token.clone());
            g.profile.as_ref().map(|p| p.id.clone())
        };
        if let Some(id) = profile_id {
            secret::store_remote_session(&id, Some(&token))?;
        }
        Ok(())
    }

    /// 转发业务命令到远程 Docker 服务端
    pub async fn invoke(&self, cmd: &str, args: Value) -> AppResult<Value> {
        let (base, session) = self.base_and_cookie().await?;
        let body = if args.is_null() { json!({}) } else { args };
        let mut req = self.api_http.post(format!("{base}/api/invoke/{cmd}")).json(&body);
        if let Some(tok) = session {
            req = req.header(reqwest::header::COOKIE, format!("{COOKIE_NAME}={tok}"));
        }
        let res = req.send().await.map_err(|e| {
            let msg = describe_reqwest_error(&e);
            AppError::Network(msg)
        })?;
        let status = res.status();
        let data: Option<Value> = res.json().await.ok();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            let ver = self.server_version().await.unwrap_or_default();
            self.set_state(ConnectionState::AuthRequired { server_version: ver }).await;
            self.emit(EVENT_REMOTE_AUTH_REQUIRED);
            return Err(parse_remote_error(status, data));
        }
        if !status.is_success() {
            return Err(parse_remote_error(status, data));
        }
        Ok(data.unwrap_or(Value::Null))
    }
}

fn extract_session_cookie(headers: &reqwest::header::HeaderMap) -> Option<String> {
    for val in headers.get_all(reqwest::header::SET_COOKIE) {
        let Ok(s) = val.to_str() else { continue };
        let Some((pair, _)) = s.split_once(';').or(Some((s, ""))) else { continue };
        let Some((k, v)) = pair.trim().split_once('=') else { continue };
        if k.trim() == COOKIE_NAME && !v.trim().is_empty() {
            return Some(v.trim().to_owned());
        }
    }
    None
}

fn parse_remote_error(status: reqwest::StatusCode, data: Option<Value>) -> AppError {
    if let Some(Value::Object(map)) = data {
        let code = map.get("code").and_then(Value::as_str).unwrap_or("");
        let message = map
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("服务端返回错误（HTTP {}）", status.as_u16()));
        let field = map.get("field").and_then(Value::as_str).map(str::to_owned);
        return match code {
            "validation" => AppError::validation(field.unwrap_or_default(), message),
            "notFound" => AppError::NotFound,
            "conflict" => AppError::Conflict(message),
            "unauthorized" => AppError::Localized {
                code: "unauthorized",
                key: "authRequired",
                message,
            },
            "tooManyRequests" => AppError::Localized {
                code: "tooManyRequests",
                key: "authLocked",
                message,
            },
            _ => AppError::Network(message),
        };
    }
    AppError::Network(format!("服务端返回错误（HTTP {}）", status.as_u16()))
}

pub(crate) fn describe_reqwest_error(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "连接远程服务端超时，请检查网络或服务端状态".into()
    } else if e.is_connect() {
        format!("无法连接到远程服务端：{e}")
    } else {
        format!("远程请求失败：{e}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_session_cookie_from_set_cookie_header() {
        let mut h = reqwest::header::HeaderMap::new();
        h.append(
            reqwest::header::SET_COOKIE,
            reqwest::header::HeaderValue::from_static("aninest_session=12345.abcdef; Path=/; HttpOnly; SameSite=Lax"),
        );
        assert_eq!(extract_session_cookie(&h).as_deref(), Some("12345.abcdef"));
    }

    #[tokio::test]
    async fn end_to_end_remote_health_auth_invoke_and_media_proxy() {
        use axum::Router;
        use axum::extract::Path;
        use axum::http::StatusCode;
        use axum::response::IntoResponse;
        use axum::routing::{get, post};

        // 起一个轻量本地 mock axum 服务端验证真实 HTTP 通信、Cookie 持久化、401 处理与流式媒体代理
        let app = Router::new()
            .route(
                "/api/health",
                get(|| async {
                    axum::Json(json!({
                        "appName": "AniNest",
                        "apiVersion": 1,
                        "status": "ok",
                        "version": "0.5.2",
                        "database": true
                    }))
                }),
            )
            .route(
                "/api/auth/status",
                get(|headers: axum::http::HeaderMap| async move {
                    let authed = headers
                        .get(axum::http::header::COOKIE)
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|c| c.contains("aninest_session=tok.ok"));
                    axum::Json(json!({ "mode": "stored", "authenticated": authed, "minLength": 6 }))
                }),
            )
            .route(
                "/api/auth/login",
                post(|axum::Json(body): axum::Json<Value>| async move {
                    if body.get("password").and_then(Value::as_str) == Some("secret123") {
                        let mut res = axum::Json(json!({ "ok": true })).into_response();
                        res.headers_mut().insert(
                            axum::http::header::SET_COOKIE,
                            axum::http::HeaderValue::from_static("aninest_session=tok.ok; Path=/; HttpOnly"),
                        );
                        res
                    } else {
                        (StatusCode::UNAUTHORIZED, axum::Json(json!({ "code": "unauthorized", "message": "密码不正确" }))).into_response()
                    }
                }),
            )
            .route(
                "/api/invoke/{cmd}",
                post(
                    |Path(cmd): Path<String>, headers: axum::http::HeaderMap, axum::Json(args): axum::Json<Value>| async move {
                        let authed = headers
                            .get(axum::http::header::COOKIE)
                            .and_then(|v| v.to_str().ok())
                            .is_some_and(|c| c.contains("aninest_session=tok.ok"));
                        if !authed {
                            return (StatusCode::UNAUTHORIZED, axum::Json(json!({ "code": "unauthorized", "message": "请先登录" }))).into_response();
                        }
                        axum::Json(json!({ "cmd": cmd, "args": args })).into_response()
                    },
                ),
            )
            .route(
                "/api/media/{id}",
                get(|Path(id): Path<i64>, headers: axum::http::HeaderMap| async move {
                    let authed = headers
                        .get(axum::http::header::COOKIE)
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|c| c.contains("aninest_session=tok.ok"));
                    if !authed {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    let range = headers.get(axum::http::header::RANGE).and_then(|v| v.to_str().ok()).unwrap_or("");
                    ([(axum::http::header::CONTENT_TYPE, "video/mp4")], format!("media-{id}:{range}")).into_response()
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let profile = RemoteProfile {
            id: "test-profile-1".into(),
            name: "测试 NAS".into(),
            url: format!("http://{addr}"),
            last_connected_at: None,
        };
        let client = Arc::new(RemoteClient::new(Some(profile.clone()), |_| {}).unwrap());

        // 1. 测试连接
        let probe = client.probe_active().await.unwrap();
        assert!(probe.ok && probe.compatible && !probe.authenticated);
        assert_eq!(probe.server_version.as_deref(), Some("0.5.2"));

        // 2. 未登录调用应返回 401
        let err = client.invoke("list_library", json!({})).await.unwrap_err();
        assert_eq!(err.code(), "unauthorized");

        // 3. 登录成功并写入凭据存储
        client.auth_login("secret123").await.unwrap();
        // 消费掉 auth_login 触发的重连唤醒许可，再验证 probe_active_without_notify 不会产生新的唤醒许可
        tokio::time::timeout(Duration::from_millis(200), client.wait_reconnect())
            .await
            .expect("auth_login 应触发重连通知");
        let silent = client.probe_active_without_notify().await.unwrap();
        assert!(silent.ok && silent.authenticated);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), client.wait_reconnect()).await.is_err(),
            "probe_active_without_notify 不得向 SSE 存入重连许可"
        );
        let resp = client.invoke("list_library", json!({ "ok": 1 })).await.unwrap();
        assert_eq!(resp["cmd"], "list_library");
        assert_eq!(resp["args"]["ok"], 1);

        // 4. 启动本机媒体代理并验证透传 Range 与 Cookie 注入
        let cancel = tokio_util::sync::CancellationToken::new();
        let proxy_base = media_proxy::spawn_media_proxy(client.clone(), cancel.clone()).unwrap();
        let media_res = reqwest::Client::new()
            .get(format!("{proxy_base}/api/media/42"))
            .header(reqwest::header::RANGE, "bytes=0-10")
            .send()
            .await
            .unwrap();
        assert_eq!(media_res.status(), reqwest::StatusCode::OK);
        assert_eq!(media_res.text().await.unwrap(), "media-42:bytes=0-10");

        cancel.cancel();
        srv_handle.abort();
        let _ = srv_handle.await;

        // 服务器离线时仍应退出本地并移除钥匙串中的会话，且返回撤销未确认的错误。
        assert!(client.auth_logout().await.is_err());
        assert_eq!(client.base_and_cookie().await.unwrap().1, None);
        assert!(secret::load_remote_session(&profile.id).is_none());
        assert!(matches!(client.state().await, ConnectionState::AuthRequired { .. }));
    }

    /// 针对真实 Docker / NAS 服务端的手工联调测试：
    /// `ANINEST_REMOTE_TEST_URL=http://192.168.3.100:8686/ cargo test --manifest-path src-tauri/Cargo.toml --lib live_remote_server_probe -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "需要可访问的远程服务端 ANINEST_REMOTE_TEST_URL"]
    async fn live_remote_server_probe() {
        let url = std::env::var("ANINEST_REMOTE_TEST_URL").expect("请设置 ANINEST_REMOTE_TEST_URL");
        let events = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let ev_clone = events.clone();
        let profile = RemoteProfile {
            id: "live-nas-test".into(),
            name: "Live NAS".into(),
            url: normalize_server_url(&url).expect("有效 URL"),
            last_connected_at: None,
        };
        let client = Arc::new(
            RemoteClient::new(Some(profile), move |ev| {
                ev_clone.lock().unwrap().push(ev.to_owned());
            })
            .unwrap(),
        );

        let probe = client.probe_active().await.expect("probe_active");
        println!("LIVE PROBE RESULT: {probe:#?}");
        assert!(probe.ok, "应成功连通真实 NAS 服务端：{:?}", probe.error);
        assert!(probe.compatible, "应兼容当前服务端版本");
        assert!(probe.server_version.is_some());

        if !probe.authenticated && probe.auth_mode.as_deref() == Some("stored") {
            let err = client.invoke("list_library", json!({})).await.expect_err("未登录调用业务接口应返回 401");
            assert_eq!(err.code(), "unauthorized");
            assert!(matches!(client.state().await, ConnectionState::AuthRequired { .. }));
            let fired = events.lock().unwrap().clone();
            assert!(
                fired.iter().any(|e| e == EVENT_REMOTE_AUTH_REQUIRED),
                "应触发 remote-auth-required 事件：{fired:?}"
            );
        }

        if let Ok(pw) = std::env::var("ANINEST_REMOTE_TEST_PASSWORD")
            && !pw.is_empty()
        {
            client.auth_login(&pw).await.expect("登录真实 NAS 服务端失败");
            let info = client.invoke("get_app_info", json!({})).await.expect("get_app_info");
            let lib = client.invoke("list_library", json!({})).await.expect("list_library");
            println!("LIVE AUTHED APP_INFO: {info}");
            println!("LIVE LIBRARY COUNT: {}", lib.as_array().map_or(0, Vec::len));
        }
    }
}
