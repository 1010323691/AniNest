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
use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

use crate::core::host::{Host, Platform};
use crate::core::{AppError, AppResult};
use crate::library::service::Library;
use crate::web_auth::{Auth, COOKIE, Mode, SESSION_SECS};
use crate::web_subtitles;

pub const BIND_ENV: &str = "ANINEST_BIND";
pub const WEB_DIR_ENV: &str = "ANINEST_WEB_DIR";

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

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = match &self {
            AppError::NotFound => StatusCode::NOT_FOUND,
            AppError::Validation { .. } | AppError::Serde(_) => StatusCode::BAD_REQUEST,
            AppError::Conflict(_) | AppError::Localized { code: "conflict", .. } => StatusCode::CONFLICT,
            AppError::Localized { code: "unauthorized", .. } => StatusCode::UNAUTHORIZED,
            AppError::Localized { code: "tooManyRequests", .. } => StatusCode::TOO_MANY_REQUESTS,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, axum::Json(self)).into_response()
    }
}

/// 请求体必须是 JSON（`Content-Type: application/json`）：跨站网页不经预检发不出这样的请求，
/// 不带请求体的空 POST 也会被拒绝，免得别的网页借用户的浏览器执行无参命令（如重置设置）
async fn invoke(State(app): State<App>, Path(cmd): Path<String>, axum::Json(args): axum::Json<Value>) -> Result<axum::Json<Value>, AppError> {
    match cmd.as_str() {
        "check_update" => Ok(axum::Json(serde_json::to_value(crate::server_update::check(&app.host).await?)?)),
        "install_update" => crate::server_update::install().await.map(|()| axum::Json(Value::Null)),
        "install_status" => Ok(axum::Json(serde_json::to_value(crate::server_update::install_status())?)),
        "list_subtitles" => {
            let video = media_path(&app, media_id(&args)?).await?;
            Ok(axum::Json(serde_json::to_value(web_subtitles::list(&video).await?)?))
        }
        "subtitle_fonts" => {
            let id = media_id(&args)?;
            let video = media_path(&app, id).await?;
            let attachments = web_subtitles::attachments(&app.host.paths.cache, id, &video)
                .await
                .unwrap_or_else(|e| {
                    tracing::warn!(error = %e, "抽取字体附件失败");
                    Vec::new()
                })
                .into_iter()
                .map(|n| {
                    format!(
                        "/api/media/{id}/fonts/{}",
                        percent_encoding::utf8_percent_encode(&n, percent_encoding::NON_ALPHANUMERIC)
                    )
                })
                .collect();
            let fallback = web_subtitles::fallback_font().map(|(name, _)| web_subtitles::FontRef {
                name,
                url: "/api/fonts/fallback".into(),
            });
            Ok(axum::Json(serde_json::to_value(web_subtitles::SubtitleFonts { fallback, attachments })?))
        }
        // 外部播放器链接：带签名、7 天有效，修改密码后失效
        "media_link" => {
            let id: i64 = serde_json::from_value(args.get("id").cloned().unwrap_or(Value::Null))?;
            Library { db: &app.host.db }.file(id).await?;
            let token = app.auth.media_token(id).await;
            Ok(axum::Json(json!(format!("/api/media/{id}?token={token}"))))
        }
        _ => crate::commands::dispatch(&app.host, &cmd, args).await.map(axum::Json),
    }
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

async fn events(State(app): State<App>) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    use futures_util::StreamExt;
    let stop = app.stop.clone();
    let stream = futures_util::stream::unfold(app.events.subscribe(), |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(name) => return Some((Ok(sse_event(name)), rx)),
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

fn media_id(args: &Value) -> AppResult<i64> {
    args.get("id").and_then(Value::as_i64).ok_or_else(|| AppError::validation("id", "缺少媒体 ID"))
}

/// 媒体库记录对应的文件路径（文件须存在）
async fn media_path(app: &App, id: i64) -> AppResult<PathBuf> {
    let file = Library { db: &app.host.db }.file(id).await?;
    let path = PathBuf::from(&file.path);
    if !path.is_file() {
        return Err(AppError::NotFound);
    }
    Ok(path)
}

async fn serve_file(path: &std::path::Path, req: Request) -> Response {
    // ServeFile 的错误类型是 Infallible：文件读取失败已体现为 404 / 500 响应
    match ServeFile::new(path).oneshot(req).await {
        Ok(res) => res.map(Body::new),
        Err(never) => match never {},
    }
}

/// 只按媒体库记录的 ID 提供文件，不接受任意路径
async fn media(State(app): State<App>, Path(id): Path<i64>, req: Request) -> Result<Response, AppError> {
    let path = media_path(&app, id).await?;
    Ok(serve_file(&path, req).await)
}

/// 一条字幕（外挂或内封），统一为 UTF-8 的 ASS 或 WebVTT
async fn subtitle(State(app): State<App>, Path((id, track)): Path<(i64, String)>) -> Result<Response, AppError> {
    let video = media_path(&app, id).await?;
    let (text, format) = web_subtitles::load(&app.host.paths.cache, id, &video, &track).await?;
    Ok(([(header::CONTENT_TYPE, format.content_type()), (header::CACHE_CONTROL, "no-cache")], text).into_response())
}

/// MKV 附带的字体（先经 `subtitle_fonts` 抽取）
async fn attachment_font(State(app): State<App>, Path((id, name)): Path<(i64, String)>, req: Request) -> Result<Response, AppError> {
    let video = media_path(&app, id).await?;
    let path = web_subtitles::attachment_path(&app.host.paths.cache, id, &video, &name).ok_or(AppError::NotFound)?;
    Ok(serve_file(&path, req).await)
}

async fn fallback_font(req: Request) -> Result<Response, AppError> {
    let (_, path) = web_subtitles::fallback_font().ok_or(AppError::NotFound)?;
    Ok(serve_file(&path, req).await)
}

fn client_ip(req: &Request) -> IpAddr {
    req.extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::from([0, 0, 0, 0]), |c| c.0.ip())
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
    if let Some(token) = cookie(req.headers(), COOKIE) {
        if app.auth.check_session(token).await {
            return next.run(req).await;
        }
    }
    if let Some(id) = path.strip_prefix("/api/media/").and_then(|id| id.parse::<i64>().ok()) {
        let token = req.uri().query().and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("token=")));
        if let Some(token) = token {
            if app.auth.check_media_token(id, token).await {
                return next.run(req).await;
            }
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

async fn with_session(app: &App, headers: &axum::http::HeaderMap) -> Response {
    let token = app.auth.issue_session().await;
    let mut res = axum::Json(json!({ "ok": true })).into_response();
    res.headers_mut().insert(header::SET_COOKIE, session_cookie(headers, &token, SESSION_SECS));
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
    Ok(with_session(&app, &headers).await)
}

async fn auth_login(State(app): State<App>, req: Request) -> Result<Response, AppError> {
    let (headers, ip, body) = read_json(req).await?;
    if let Some(secs) = app.auth.locked(ip) {
        return Ok(too_many(secs));
    }
    if !matches!(app.auth.mode().await, Mode::Stored) || !app.auth.verify_password(&str_field(&body, "password")).await {
        app.auth.record_failure(ip);
        tracing::warn!(%ip, "网页登录失败");
        return Ok(unauthorized("authWrongPassword", "密码不正确"));
    }
    app.auth.record_success(ip);
    Ok(with_session(&app, &headers).await)
}

async fn auth_logout(req: Request) -> Response {
    let mut res = axum::Json(json!({ "ok": true })).into_response();
    res.headers_mut().insert(header::SET_COOKIE, session_cookie(req.headers(), "", 0));
    res
}

async fn auth_change(State(app): State<App>, req: Request) -> Result<Response, AppError> {
    let (headers, ip, body) = read_json(req).await?;
    if let Some(secs) = app.auth.locked(ip) {
        return Ok(too_many(secs));
    }
    match app.auth.change(&str_field(&body, "current"), &str_field(&body, "password")).await {
        Ok(()) => {
            tracing::info!("已修改网页访问密码");
            Ok(with_session(&app, &headers).await)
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
    let index = web_dir.join("index.html");
    Router::new()
        .route("/api/invoke/{cmd}", post(invoke))
        .route("/api/events", get(events))
        .route("/api/media/{id}", get(media))
        .route("/api/media/{id}/subtitles/{track}", get(subtitle))
        .route("/api/media/{id}/fonts/{name}", get(attachment_font))
        .route("/api/fonts/fallback", get(fallback_font))
        .route("/api/health", get(health))
        .route("/api/auth/status", get(auth_status))
        .route("/api/auth/setup", post(auth_setup))
        .route("/api/auth/login", post(auth_login))
        .route("/api/auth/logout", post(auth_logout))
        .route("/api/auth/password", post(auth_change))
        // 前端路由刷新时回到 index.html
        .fallback_service(ServeDir::new(web_dir).fallback(ServeFile::new(index)))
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
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            stop.cancel();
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

    #[test]
    fn parses_cookies() {
        let mut h = axum::http::HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_static("a=1; aninest_session=x.y; b=2"));
        assert_eq!(cookie(&h, COOKIE), Some("x.y"));
        assert_eq!(cookie(&h, "c"), None);
    }
}
