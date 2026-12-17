//! 服务端版：无界面运行在 NAS / Docker / 任意电脑上，通过浏览器访问。
//!
//! - `POST /api/invoke/{命令}`：与桌面版 IPC 相同的命令，参数为 JSON 对象
//! - `GET /api/events`：后台事件（SSE），界面据此刷新
//! - `GET /api/media/{id}`：媒体库文件，支持 Range，供网页播放器与外部播放器（VLC、mpv、Infuse）使用
//! - `GET /api/media/{id}/subtitles/{track}`、`/api/media/{id}/fonts/{name}`、`/api/fonts/fallback`：网页版字幕（见 [`crate::web_subtitles`]）
//! - `GET /api/media/{id}`：媒体库文件，支持 Range，供网页播放器与外部播放器（VLC、mpv、Infuse）使用；
//!   外部播放器用带签名、有时效的 `?token=` 链接（`media_link` 命令生成），不再需要把密码写进链接
//! - `/api/auth/*`：访问密码的设置、登录（会话 Cookie）、退出与修改，见 [`crate::web_auth`]
//! - `GET /api/health`：健康检查（数据库与下载内核），不需要登录
//! - 其他路径：网页界面静态文件（`ANINEST_WEB_DIR`，默认 `./dist`）
//!
//! 环境变量：`ANINEST_BIND`（默认 `0.0.0.0:8686`）、
//! `ANINEST_AUTH=off`（关闭访问控制，仅在反向代理已负责鉴权时使用）。

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tower::ServiceExt;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::services::{ServeDir, ServeFile};

use crate::core::host::{Host, Platform};
use crate::core::{AppError, AppResult};
use crate::library::service::Library;
use crate::media_http;
use crate::web_auth::{Auth, COOKIE, Mode, SESSION_SECS};

pub const BIND_ENV: &str = "ANINEST_BIND";
pub const WEB_DIR_ENV: &str = "ANINEST_WEB_DIR";
const BACKUP_IMPORT_LIMIT_BYTES: usize = 64 * 1024 * 1024;

struct Web(broadcast::Sender<&'static str>);

impl Platform for Web {
    fn emit(&self, event: &'static str) {
        // 没有打开的网页时无人接收，忽略即可
        let _ = self.0.send(event);
    }
}

#[derive(Clone)]
struct App {
    host: Host,
    events: broadcast::Sender<&'static str>,
    auth: Arc<Auth>,
    /// 收到退出信号后结束 SSE 长连接，否则平滑关闭会一直等打开着的网页
    stop: tokio_util::sync::CancellationToken,
}

impl axum::extract::FromRef<App> for Host {
    fn from_ref(app: &App) -> Host {
        app.host.clone()
    }
}

tokio::task_local! {
    /// 只在当前请求内持有登录信息，不写入租约或日志。
    static STREAM_SESSION: (Arc<Auth>, String);
}

/// 获取资源可能跨越登出或改密。与撤销操作共用租约表锁，在登记前复核。
pub(crate) async fn check_stream_session() -> AppResult<()> {
    if let Ok((auth, token)) = STREAM_SESSION.try_with(Clone::clone)
        && !auth.check_session(&token).await
    {
        return Err(AppError::Localized {
            code: "unauthorized",
            key: "authRequired",
            message: "请重新登录".into(),
        });
    }
    Ok(())
}

/// 请求体必须是 JSON（`Content-Type: application/json`）：跨站网页不经预检发不出这样的请求，
/// 不带请求体的空 POST 也会被拒绝，免得别的网页借用户的浏览器执行无参命令（如重置设置）
async fn invoke(
    State(app): State<App>,
    Path(cmd): Path<String>,
    headers: axum::http::HeaderMap,
    axum::Json(args): axum::Json<Value>,
) -> Result<axum::Json<Value>, AppError> {
    let session_token = cookie(&headers, COOKIE).map(str::to_owned);
    match cmd.as_str() {
        "check_update" => Ok(axum::Json(serde_json::to_value(crate::server_update::check(&app.host).await?)?)),
        "install_update" => crate::server_update::install().await.map(|()| axum::Json(Value::Null)),
        "install_status" => Ok(axum::Json(serde_json::to_value(crate::server_update::install_status())?)),
        // 外部播放器链接：带签名、7 天有效，修改密码后失效
        "media_link" => {
            let id: i64 = serde_json::from_value(args.get("id").cloned().unwrap_or(Value::Null))?;
            Library { db: &app.host.db }.file(id).await?;
            let token = app.auth.media_token(id).await;
            Ok(axum::Json(json!(format!("/api/media/{id}?token={token}"))))
        }
        _ => {
            let scope = crate::online::scope_of_session(session_token.as_deref());
            let request = crate::online::OWNER_SCOPE.scope(scope, crate::commands::dispatch(&app.host, &cmd, args));
            if matches!(cmd.as_str(), "create_stream" | "start_source_probe") && app.auth.mode().await == Mode::Stored {
                STREAM_SESSION
                    .scope((app.auth, session_token.unwrap_or_default()), request)
                    .await
                    .map(axum::Json)
            } else {
                request.await.map(axum::Json)
            }
        }
    }
}

async fn import_backup(State(app): State<App>, axum::Json(args): axum::Json<Value>) -> Result<axum::Json<Value>, AppError> {
    crate::commands::dispatch(&app.host, "import_data", args).await.map(axum::Json)
}

/// 拒绝来自其他网站的写请求：带 `Origin` 的请求，其主机必须与 `Host` 相同（反向代理需保留 Host）
async fn same_origin(req: Request, next: Next) -> Response {
    if req.method() != axum::http::Method::GET && req.method() != axum::http::Method::HEAD && !origin_matches(req.headers()) {
        return (StatusCode::FORBIDDEN, "cross-origin request rejected").into_response();
    }
    next.run(req).await
}

fn origin_matches(headers: &axum::http::HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else { return true };
    let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else {
        return false;
    };
    origin
        .to_str()
        .ok()
        .and_then(|o| o.split_once("://"))
        .is_some_and(|(_, authority)| authority.eq_ignore_ascii_case(host))
}

async fn events(State(app): State<App>, req: Request) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    use futures_util::StreamExt;
    let stop = app.stop.clone();
    let session = cookie(req.headers(), COOKIE).map(str::to_owned);
    let authentication = (app.auth, session);
    let stream = futures_util::stream::unfold((app.events.subscribe(), authentication), |(mut rx, (auth, session))| async move {
        loop {
            match rx.recv().await {
                Ok(name) => {
                    if auth.mode().await != Mode::Off {
                        let token = session.as_deref()?;
                        if !auth.check_session(token).await {
                            return None;
                        }
                    }
                    return Some((Ok(sse_event(name)), (rx, (auth, session))));
                }
                // 积压时丢掉旧事件：界面收到任一事件都会整体刷新对应数据
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
    .take_until(async move { stop.cancelled().await });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// 后台事件。data 不能为空：浏览器（EventSource）会丢弃没有 data 的事件，网页版就收不到任何后台变更
fn sse_event(name: &'static str) -> Event {
    Event::default().event(name).data(name)
}

const TRUST_PROXY_ENV: &str = "ANINEST_TRUST_PROXY";

fn client_ip(req: &Request) -> IpAddr {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::from([0, 0, 0, 0]), |c| c.0.ip());
    let trusted = std::env::var(TRUST_PROXY_ENV).ok();
    resolve_client_ip(peer, req.headers(), trusted.as_deref())
}

/// 解析客户端 IP：仅在配置了 `ANINEST_TRUST_PROXY` 且直连来源受信任时读取 `X-Forwarded-For` / `X-Real-IP`。
/// `ANINEST_TRUST_PROXY` 支持 `1`/`true`/`*`（信任所有反代来源）或逗号分隔的代理 IP 列表（如 `127.0.0.1,::1,172.17.0.1`）。
fn resolve_client_ip(peer: IpAddr, headers: &axum::http::HeaderMap, trust_proxy: Option<&str>) -> IpAddr {
    let Some(raw) = trust_proxy.map(str::trim).filter(|v| !v.is_empty()) else {
        return peer;
    };
    if raw.eq_ignore_ascii_case("0") || raw.eq_ignore_ascii_case("false") || raw.eq_ignore_ascii_case("off") {
        return peer;
    }
    let trust_all = raw == "1" || raw == "*" || raw.eq_ignore_ascii_case("true");
    let trusted_ips: Vec<IpAddr> = if trust_all {
        Vec::new()
    } else {
        raw.split(',').filter_map(|s| s.trim().parse::<IpAddr>().ok()).collect()
    };
    if !trust_all && !trusted_ips.contains(&peer) {
        return peer;
    }
    let chain: Vec<IpAddr> = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|s| s.trim().parse::<IpAddr>().ok())
        .collect();
    if !chain.is_empty() {
        if trust_all {
            return chain[0];
        }
        // 从右往左跳过受信任的代理，取最右侧的真实客户端 IP
        if let Some(&ip) = chain.iter().rev().find(|ip| !trusted_ips.contains(ip)) {
            return ip;
        }
        return chain[0];
    }
    if let Some(ip) = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<IpAddr>().ok())
    {
        return ip;
    }
    peer
}

fn cookie<'a>(headers: &'a axum::http::HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

fn unauthorized(key: &'static str, message: &str) -> Response {
    AppError::Localized {
        code: "unauthorized",
        key,
        message: message.into(),
    }
    .into_response()
}

fn too_many(secs: u64) -> Response {
    let mut res = AppError::Localized {
        code: "tooManyRequests",
        key: "authLocked",
        message: format!("登录失败次数过多，请 {} 分钟后再试", secs.div_ceil(60)),
    }
    .into_response();
    if let Ok(v) = HeaderValue::from_str(&secs.to_string()) {
        res.headers_mut().insert(header::RETRY_AFTER, v);
    }
    res
}

/// 不需要登录的路径：界面静态文件、登录相关接口（修改密码除外）、健康检查
fn is_public(path: &str) -> bool {
    !path.starts_with("/api/") || path == "/api/health" || (path.starts_with("/api/auth/") && path != "/api/auth/password")
}

/// 访问控制：会话 Cookie；媒体文件也接受签名链接（外部播放器）
async fn auth(State(app): State<App>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    if is_public(&path) {
        return next.run(req).await;
    }
    let mode = app.auth.mode().await;
    match mode {
        Mode::Off => return next.run(req).await,
        Mode::Setup if path == APP_INFO_PATH => return public_app_info(),
        Mode::Setup => return unauthorized("authSetupRequired", "请先设置访问密码"),
        Mode::Stored => {}
    }
    if let Some(token) = cookie(req.headers(), COOKIE)
        && app.auth.check_session(token).await
    {
        return next.run(req).await;
    }
    if let Some(id) = path.strip_prefix("/api/media/").and_then(|id| id.parse::<i64>().ok()) {
        let token = req.uri().query().and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("token=")));
        if let Some(token) = token
            && app.auth.check_media_token(id, token).await
        {
            return next.run(req).await;
        }
    }
    if path == APP_INFO_PATH {
        return public_app_info();
    }
    unauthorized("authRequired", "请先登录")
}

/// 版本查询的调用路径
const APP_INFO_PATH: &str = "/api/invoke/get_app_info";

/// 未登录时的版本查询只给名称和版本号（与 `/api/health` 相同的信息，不含目录等）。
/// 旧版网页（0.2.x）一键更新后靠轮询它发现版本变化再刷新；0.3.0 起接口要登录，旧页面拿到 401 会一直转圈。
fn public_app_info() -> Response {
    axum::Json(json!({ "name": "AniNest", "version": env!("CARGO_PKG_VERSION"), "mode": "server" })).into_response()
}

fn session_cookie(req_headers: &axum::http::HeaderMap, value: &str, max_age: i64) -> HeaderValue {
    // 经 HTTPS 反向代理访问时加 Secure
    let secure = req_headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("https"));
    let raw = format!(
        "{COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{}",
        if secure { "; Secure" } else { "" }
    );
    HeaderValue::from_str(&raw).unwrap_or_else(|_| HeaderValue::from_static(""))
}

async fn read_json(req: Request) -> Result<(axum::http::HeaderMap, IpAddr, Value), AppError> {
    let ip = client_ip(&req);
    let (parts, body) = req.into_parts();
    let is_json = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    if !is_json {
        return Err(AppError::validation("body", "需要 JSON 请求体"));
    }
    let bytes = axum::body::to_bytes(body, 64 * 1024)
        .await
        .map_err(|e| AppError::validation("body", e.to_string()))?;
    Ok((parts.headers, ip, serde_json::from_slice(&bytes)?))
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn with_session(headers: &axum::http::HeaderMap, token: &str) -> Response {
    let mut res = axum::Json(json!({ "ok": true })).into_response();
    res.headers_mut().insert(header::SET_COOKIE, session_cookie(headers, token, SESSION_SECS));
    res
}

async fn auth_status(State(app): State<App>, req: Request) -> axum::Json<Value> {
    let mode = app.auth.mode().await;
    let authenticated = match mode {
        Mode::Off => true,
        Mode::Setup => false,
        Mode::Stored => match cookie(req.headers(), COOKIE) {
            Some(t) => app.auth.check_session(t).await,
            None => false,
        },
    };
    axum::Json(json!({ "mode": mode, "authenticated": authenticated, "minLength": crate::web_auth::MIN_PASSWORD_LEN }))
}

async fn auth_setup(State(app): State<App>, req: Request) -> Result<Response, AppError> {
    let (headers, _, body) = read_json(req).await?;
    app.auth.setup(&str_field(&body, "password")).await?;
    tracing::info!("已设置网页访问密码");
    Ok(with_session(&headers, &app.auth.issue_session().await?))
}

async fn auth_login(State(app): State<App>, req: Request) -> Result<Response, AppError> {
    let (headers, ip, body) = read_json(req).await?;
    if let Some(secs) = app.auth.locked(ip) {
        return Ok(too_many(secs));
    }
    let Some(token) = app.auth.login(&str_field(&body, "password")).await? else {
        app.auth.record_failure(ip);
        tracing::warn!(%ip, "网页登录失败");
        return Ok(unauthorized("authWrongPassword", "密码不正确"));
    };
    app.auth.record_success(ip);
    Ok(with_session(&headers, &token))
}

async fn auth_logout(State(app): State<App>, req: Request) -> Result<Response, AppError> {
    // 只撤销这个登录会话的在线租约
    let scope = crate::online::scope_of_session(cookie(req.headers(), COOKIE));
    if let Some(token) = cookie(req.headers(), COOKIE) {
        app.auth.revoke_session(token).await?;
    }
    app.host.online.revoke(&scope).await;
    let mut res = axum::Json(json!({ "ok": true })).into_response();
    res.headers_mut().insert(header::SET_COOKIE, session_cookie(req.headers(), "", 0));
    Ok(res)
}

async fn auth_change(State(app): State<App>, req: Request) -> Result<Response, AppError> {
    let (headers, ip, body) = read_json(req).await?;
    if let Some(secs) = app.auth.locked(ip) {
        return Ok(too_many(secs));
    }
    match app.auth.change(&str_field(&body, "current"), &str_field(&body, "password")).await {
        Ok(()) => {
            tracing::info!("已修改网页访问密码");
            // 旧凭据授权的在线租约全部撤销
            app.host.online.revoke("s").await;
            Ok(with_session(&headers, &app.auth.issue_session().await?))
        }
        Err(e) => {
            if matches!(
                e,
                AppError::Validation {
                    key: Some("authWrongPassword"),
                    ..
                }
            ) {
                app.auth.record_failure(ip);
            }
            Err(e)
        }
    }
}

/// 健康检查：数据库可用、下载内核没有出错（没有内核的构建视为正常，其他功能照常可用）
async fn health(State(app): State<App>) -> Response {
    let db_ok = sqlx::query_scalar::<_, i64>("SELECT 1").fetch_one(&app.host.db).await.is_ok();
    let engine = app.host.engine.status().await;
    let body = json!({
        "appName": "AniNest",
        "apiVersion": 1,
        "status": if db_ok { "ok" } else { "error" },
        "version": env!("CARGO_PKG_VERSION"),
        "database": db_ok,
        "engine": engine,
    });
    let engine_failed = matches!(engine, crate::downloader::engine::EngineStatus::Error { .. });
    let status = if db_ok && !engine_failed {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, axum::Json(body)).into_response()
}

fn router(app: App, web_dir: PathBuf) -> Router {
    let files = ServeDir::new(&web_dir);
    let pages = files.clone().fallback(ServeFile::new(web_dir.join("index.html")));
    Router::new()
        .route("/api/invoke/{cmd}", post(invoke))
        // 备份改用路由专用的大小限制，读取 JSON 前先拒绝声明过大的上传。
        .route(
            "/api/invoke/import_data",
            post(import_backup)
                .route_layer(DefaultBodyLimit::disable())
                .layer(RequestBodyLimitLayer::new(BACKUP_IMPORT_LIMIT_BYTES)),
        )
        .route("/api/events", get(events))
        .merge(media_http::routes())
        .route("/api/health", get(health))
        .route("/api/auth/status", get(auth_status))
        .route("/api/auth/setup", post(auth_setup))
        .route("/api/auth/login", post(auth_login))
        .route("/api/auth/logout", post(auth_logout))
        .route("/api/auth/password", post(auth_change))
        // SPA 页面走首页。未知 API 和缺失资源返回真实的 404。
        .fallback_service(tower::service_fn(move |req: Request| {
            let files = files.clone();
            let pages = pages.clone();
            async move {
                let path = req.uri().path();
                if path == "/api" || path.starts_with("/api/") {
                    return Ok::<_, Infallible>(AppError::NotFound.into_response());
                }
                if path.starts_with("/assets/") || std::path::Path::new(path).extension().is_some() {
                    files.oneshot(req).await.map(IntoResponse::into_response)
                } else {
                    pages.oneshot(req).await.map(IntoResponse::into_response)
                }
            }
        }))
        .layer(middleware::from_fn(same_origin))
        .layer(middleware::from_fn_with_state(app.clone(), auth))
        .with_state(app)
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = term => {}
    }
}

pub async fn run() -> AppResult<()> {
    let state = crate::init_state().await?;
    let (tx, _) = broadcast::channel(64);
    let host = Host::new(state, Box::new(Web(tx.clone())), None);
    crate::start_background(&host);

    let bind = std::env::var(BIND_ENV).unwrap_or_else(|_| "0.0.0.0:8686".into());
    let web_dir = std::env::var_os(WEB_DIR_ENV).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("dist"));
    let auth = Arc::new(Auth::load(host.db.clone()).await?);
    match auth.mode().await {
        Mode::Off => tracing::warn!("ANINEST_AUTH=off：已关闭访问控制，请确认反向代理已负责鉴权"),
        Mode::Setup => tracing::warn!("尚未设置访问密码：首次打开网页时需先设置"),
        Mode::Stored => {}
    }
    if std::env::var(crate::server_update::UPDATER_TOKEN_ENV).is_ok_and(|t| t == "aninest-updater") {
        tracing::warn!("更新器口令仍是默认值 aninest-updater：请在 .env 里把 UPDATER_TOKEN 改成随机字符串");
    }
    let stop = tokio_util::sync::CancellationToken::new();
    let app = App {
        host: host.clone(),
        events: tx,
        auth,
        stop: stop.clone(),
    };
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .map_err(|e| AppError::Platform(format!("无法监听 {bind}：{e}")))?;
    tracing::info!(%bind, web_dir = %web_dir.display(), "网页服务已启动");
    axum::serve(listener, router(app, web_dir).into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown({
            let host = host.clone();
            async move {
                shutdown_signal().await;
                stop.cancel();
                // HTTP 优雅退出要等在途响应结束：先撤销在线租约，长等的 Range / HLS 请求立即结束
                host.online.shutdown().await;
            }
        })
        .await?;
    tracing::info!("正在退出");
    host.shutdown().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_origin() {
        use axum::http::HeaderMap;
        let h = |origin: Option<&str>, host: &str| {
            let mut m = HeaderMap::new();
            m.insert(header::HOST, HeaderValue::from_str(host).expect("host"));
            if let Some(o) = origin {
                m.insert(header::ORIGIN, HeaderValue::from_str(o).expect("origin"));
            }
            m
        };
        assert!(origin_matches(&h(None, "nas:8686")));
        assert!(origin_matches(&h(Some("http://nas:8686"), "nas:8686")));
        assert!(origin_matches(&h(Some("https://NAS:8686"), "nas:8686")));
        assert!(!origin_matches(&h(Some("https://evil.example"), "nas:8686")));
        assert!(!origin_matches(&h(Some("http://nas:8687"), "nas:8686")));
        assert!(!origin_matches(&h(Some("null"), "nas:8686")));
    }

    #[test]
    fn compares_passwords() {
        use crate::web_auth::constant_time_eq;
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }

    #[test]
    fn public_paths() {
        assert!(is_public("/"));
        assert!(is_public("/assets/index.js"));
        assert!(is_public("/api/health"));
        assert!(is_public("/api/auth/login"));
        assert!(!is_public("/api/auth/password"));
        assert!(!is_public("/api/invoke/get_settings"));
        assert!(!is_public("/api/media/1"));
        assert!(!is_public("/api/events"));
    }

    #[tokio::test]
    async fn sse_events_carry_data() {
        let stream = futures_util::stream::iter([Ok::<_, Infallible>(sse_event("subscriptions-changed"))]);
        let body = axum::body::to_bytes(Sse::new(stream).into_response().into_body(), 4096).await.expect("body");
        let text = String::from_utf8(body.to_vec()).expect("utf8");
        assert!(text.contains("event: subscriptions-changed\n"), "{text}");
        assert!(text.contains("\ndata: "), "没有 data 行的事件会被浏览器丢弃：{text}");
    }

    #[tokio::test]
    async fn creating_after_logout_rechecks_the_request_session() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("auth.db")).await.unwrap();
        let auth = Arc::new(Auth::load(db).await.unwrap());
        if auth.mode().await == Mode::Off {
            return;
        }
        if auth.mode().await == Mode::Setup {
            auth.setup("test-pass-78").await.unwrap();
        }
        let session = auth.issue_session().await.unwrap();
        let other = auth.issue_session().await.unwrap();
        STREAM_SESSION
            .scope((auth.clone(), session.clone()), async {
                check_stream_session().await.unwrap();
                auth.revoke_session(&session).await.unwrap();
                assert!(check_stream_session().await.is_err());
            })
            .await;
        STREAM_SESSION.scope((auth, other), check_stream_session()).await.unwrap();
    }

    #[test]
    fn parses_cookies() {
        let mut h = axum::http::HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_static("a=1; aninest_session=x.y; b=2"));
        assert_eq!(cookie(&h, COOKIE), Some("x.y"));
        assert_eq!(cookie(&h, "c"), None);
    }

    #[test]
    fn resolves_client_ip_only_for_trusted_proxies() {
        let peer: IpAddr = "127.0.0.1".parse().unwrap();
        let mut h = axum::http::HeaderMap::new();
        h.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.9, 10.0.0.2"));
        h.insert("x-real-ip", HeaderValue::from_static("198.51.100.4"));

        // 默认不信任代理头，防伪造
        assert_eq!(resolve_client_ip(peer, &h, None), peer);
        assert_eq!(resolve_client_ip(peer, &h, Some("false")), peer);
        // 信任所有反代时取最左客户端 IP
        assert_eq!(resolve_client_ip(peer, &h, Some("true")), "203.0.113.9".parse::<IpAddr>().unwrap());
        // 信任指定代理列表时，直连非受信任代理则忽略代理头
        assert_eq!(resolve_client_ip(peer, &h, Some("10.0.0.2")), peer);
        // 直连和末跳均在受信任列表时跳过受信任代理取真实 IP
        assert_eq!(
            resolve_client_ip(peer, &h, Some("127.0.0.1, 10.0.0.2")),
            "203.0.113.9".parse::<IpAddr>().unwrap()
        );
        // 多个 X-Forwarded-For 头按顺序合并，从右往左跳过受信任代理
        h.append("x-forwarded-for", HeaderValue::from_static("198.51.100.9, 10.0.0.2"));
        assert_eq!(
            resolve_client_ip(peer, &h, Some("127.0.0.1, 10.0.0.2")),
            "198.51.100.9".parse::<IpAddr>().unwrap()
        );
        // 没有 X-Forwarded-For 时回退 X-Real-IP
        h.remove("x-forwarded-for");
        assert_eq!(resolve_client_ip(peer, &h, Some("127.0.0.1")), "198.51.100.4".parse::<IpAddr>().unwrap());
    }
}
