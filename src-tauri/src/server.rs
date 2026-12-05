//! 服务端版：无界面运行在 NAS / Docker / 任意电脑上，通过浏览器访问。
//!
//! - `POST /api/invoke/{命令}`：与桌面版 IPC 相同的命令，参数为 JSON 对象
//! - `GET /api/events`：后台事件（SSE），界面据此刷新
//! - `GET /api/media/{id}`：媒体库文件，支持 Range，供网页播放器与外部播放器（VLC、mpv、Infuse）使用
//! - `GET /api/media/{id}/subtitles/{track}`、`/api/media/{id}/fonts/{name}`、`/api/fonts/fallback`：网页版字幕（见 [`crate::web_subtitles`]）
//! - 其他路径：网页界面静态文件（`ANINEST_WEB_DIR`，默认 `./dist`）
//!
//! 环境变量：`ANINEST_BIND`（默认 `0.0.0.0:8686`）、`ANINEST_PASSWORD`（设置后浏览器需输入密码）。

use std::convert::Infallible;
use std::path::PathBuf;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use serde_json::Value;
use tokio::sync::broadcast;
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

use crate::core::host::{Host, Platform};
use crate::core::{AppError, AppResult};
use crate::library::service::Library;
use crate::web_subtitles;

pub const BIND_ENV: &str = "ANINEST_BIND";
pub const PASSWORD_ENV: &str = "ANINEST_PASSWORD";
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
    password: Option<String>,
    /// 收到退出信号后结束 SSE 长连接，否则平滑关闭会一直等打开着的网页
    stop: tokio_util::sync::CancellationToken,
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = match &self {
            AppError::NotFound => StatusCode::NOT_FOUND,
            AppError::Validation { .. } | AppError::Serde(_) => StatusCode::BAD_REQUEST,
            AppError::Conflict(_) => StatusCode::CONFLICT,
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
                Ok(name) => return Some((Ok(Event::default().event(name).data("")), rx)),
                // 积压时丢掉旧事件：界面收到任一事件都会整体刷新对应数据
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    })
    .take_until(async move { stop.cancelled().await });
    Sse::new(stream).keep_alive(KeepAlive::default())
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

/// 设置了访问密码时要求 HTTP Basic 认证（用户名任意）
async fn auth(State(app): State<App>, req: Request, next: Next) -> Response {
    let Some(expected) = &app.password else { return next.run(req).await };
    let ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b.trim()).ok())
        .and_then(|raw| String::from_utf8(raw).ok())
        .and_then(|cred| cred.split_once(':').map(|(_, pw)| pw.to_owned()))
        .is_some_and(|pw| constant_time_eq(pw.as_bytes(), expected.as_bytes()));
    if ok {
        return next.run(req).await;
    }
    let mut res = StatusCode::UNAUTHORIZED.into_response();
    res.headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Basic realm=\"AniNest\", charset=\"UTF-8\""));
    res
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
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
    let password = std::env::var(PASSWORD_ENV).ok().filter(|p| !p.is_empty());
    if password.is_none() {
        tracing::warn!("未设置 {PASSWORD_ENV}：局域网内任何人都能打开界面，请勿直接暴露到公网");
    }
    let stop = tokio_util::sync::CancellationToken::new();
    let app = App {
        host: host.clone(),
        events: tx,
        password,
        stop: stop.clone(),
    };
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .map_err(|e| AppError::Platform(format!("无法监听 {bind}：{e}")))?;
    tracing::info!(%bind, web_dir = %web_dir.display(), "网页服务已启动");
    axum::serve(listener, router(app, web_dir))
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
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
