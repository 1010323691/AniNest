//! 播放页用的媒体 HTTP 路由：服务端版挂在网页服务上（经访问控制），桌面版挂在只监听本机的媒体服务上。
//!
//! - `GET /api/media/{id}`：媒体库文件，支持 Range
//! - `GET /api/media/{id}/hls/{index.m3u8 | init.mp4 | n.m4s}`：MKV 实时转封装成的 HLS（见 [`crate::hls`]），给播不了 MKV 的 WebKit 用
//! - `GET /api/media/{id}/hls-aac/{同上}`：同样的 HLS，但杜比音轨也转成 AAC，给 Chromium 上的 hls.js 用
//! - `GET /api/media/{id}/subtitles/{track}`、`/api/media/{id}/fonts/{name}`、`/api/fonts/fallback`：字幕与字体（见 [`crate::web_subtitles`]）
//!
//! 桌面版的媒体服务（[`spawn_local`]）：监听 `127.0.0.1` 的随机端口，路径前缀是每次启动随机生成的令牌，
//! 不知道令牌的本机程序或网页读不到媒体库。播放页从 `get_media_base` 命令拿到这个地址。

use std::path::PathBuf;
use std::sync::OnceLock;

use axum::Router;
use axum::body::Body;
use axum::extract::{FromRef, Path, Request, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::hls;
use crate::library::service::Library;
use crate::web_subtitles;

/// 桌面版本机媒体服务的地址（`http://127.0.0.1:{端口}/{令牌}`），服务端版为空
static LOCAL_BASE: OnceLock<String> = OnceLock::new();

pub fn local_base() -> Option<&'static str> {
    LOCAL_BASE.get().map(String::as_str)
}

/// 接口错误转成 HTTP 响应：状态码按错误种类，正文是与桌面版 IPC 相同的 JSON
impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = match &self {
            AppError::NotFound => axum::http::StatusCode::NOT_FOUND,
            AppError::Validation { .. } | AppError::Serde(_) => axum::http::StatusCode::BAD_REQUEST,
            AppError::Conflict(_) | AppError::Localized { code: "conflict", .. } => axum::http::StatusCode::CONFLICT,
            AppError::Localized { code: "unauthorized", .. } => axum::http::StatusCode::UNAUTHORIZED,
            AppError::Localized { code: "tooManyRequests", .. } => axum::http::StatusCode::TOO_MANY_REQUESTS,
            _ => axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, axum::Json(self)).into_response()
    }
}

/// 媒体库记录对应的文件路径（文件须存在）
pub async fn media_path(host: &Host, id: i64) -> AppResult<PathBuf> {
    let file = Library { db: &host.db }.file(id).await?;
    let path = PathBuf::from(&file.path);
    if !path.is_file() {
        return Err(AppError::NotFound);
    }
    Ok(path)
}

pub async fn serve_file(path: &std::path::Path, req: Request) -> Response {
    // ServeFile 的错误类型是 Infallible：文件读取失败已体现为 404 / 500 响应
    match ServeFile::new(path).oneshot(req).await {
        Ok(res) => res.map(Body::new),
        Err(never) => match never {},
    }
}

/// 只按媒体库记录的 ID 提供文件，不接受任意路径
async fn media(State(host): State<Host>, Path(id): Path<i64>, req: Request) -> Result<Response, AppError> {
    let path = media_path(&host, id).await?;
    Ok(serve_file(&path, req).await)
}

/// 一次 HLS 请求（读 Cues 或一个分片）的时限
const HLS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// MKV 转封装的 HLS：播放列表、初始化段、媒体段。不支持的文件回 415，播放页据此转到 mpv
async fn hls_file(state: State<Host>, path: Path<(i64, String)>) -> Result<Response, AppError> {
    hls_part(state, path, hls::Target::Native).await
}

async fn hls_aac_file(state: State<Host>, path: Path<(i64, String)>) -> Result<Response, AppError> {
    hls_part(state, path, hls::Target::Mse).await
}

async fn hls_part(State(host): State<Host>, Path((id, name)): Path<(i64, String)>, target: hls::Target) -> Result<Response, AppError> {
    let video = media_path(&host, id).await?;
    let path = crate::library::fsutil::long_path(&video);
    enum Part {
        Playlist,
        Init,
        Segment(usize),
    }
    let part = match name.as_str() {
        "index.m3u8" => Part::Playlist,
        "init.mp4" => Part::Init,
        n => Part::Segment(n.strip_suffix(".m4s").and_then(|n| n.parse().ok()).ok_or(AppError::NotFound)?),
    };
    let task = tokio::task::spawn_blocking(move || match part {
        Part::Playlist => hls::playlist(&path, target).map(|t| ("application/vnd.apple.mpegurl", t.into_bytes())),
        Part::Init => hls::init(&path, target).map(|b| ("video/mp4", b)),
        Part::Segment(n) => hls::segment(&path, n, target).map(|b| ("video/iso.segment", b)),
    });
    // 网络盘卡住时读取不会返回：请求按时失败，播放页报错，不一直转圈（阻塞线程无法取消）
    let res = tokio::time::timeout(HLS_TIMEOUT, task)
        .await
        .map_err(|_| AppError::Platform("读取媒体文件超时".into()))?
        .map_err(|e| AppError::Platform(format!("转封装任务异常：{e}")))?;
    match res {
        Ok((kind, body)) => Ok(([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "no-cache")], body).into_response()),
        Err(hls::Error::Unsupported(reason)) => {
            tracing::info!(id, %reason, "这个文件不能转封装成 HLS");
            Ok((axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE, reason).into_response())
        }
        Err(hls::Error::NotFound) => Err(AppError::NotFound),
        // hls.js 与 Safari 对 5xx 会重试，对 4xx 直接判为失败
        Err(hls::Error::Retry) => Ok((
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "1")],
            "转码正在切换位置，请重试",
        )
            .into_response()),
        Err(hls::Error::Io(e)) => Err(e.into()),
    }
}

/// 一条字幕（外挂或内封），统一为 UTF-8 的 ASS 或 WebVTT
async fn subtitle(State(host): State<Host>, Path((id, track)): Path<(i64, String)>) -> Result<Response, AppError> {
    let video = media_path(&host, id).await?;
    let (text, format) = web_subtitles::load(&host.paths.cache, id, &video, &track).await?;
    Ok(([(header::CONTENT_TYPE, format.content_type()), (header::CACHE_CONTROL, "no-cache")], text).into_response())
}

/// MKV 附带的字体（先经 `subtitle_fonts` 抽取）
async fn attachment_font(State(host): State<Host>, Path((id, name)): Path<(i64, String)>, req: Request) -> Result<Response, AppError> {
    let video = media_path(&host, id).await?;
    let path = web_subtitles::attachment_path(&host.paths.cache, id, &video, &name).ok_or(AppError::NotFound)?;
    Ok(serve_file(&path, req).await)
}

async fn fallback_font(req: Request) -> Result<Response, AppError> {
    let (_, path) = web_subtitles::fallback_font().ok_or(AppError::NotFound)?;
    Ok(serve_file(&path, req).await)
}

/// 媒体与字幕路由，状态里要能取出 [`Host`]
pub fn routes<S>() -> Router<S>
where
    Host: FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/api/media/{id}", get(media))
        .route("/api/media/{id}/hls/{name}", get(hls_file))
        .route("/api/media/{id}/hls-aac/{name}", get(hls_aac_file))
        .route("/api/media/{id}/subtitles/{track}", get(subtitle))
        .route("/api/media/{id}/fonts/{name}", get(attachment_font))
        .route("/api/fonts/fallback", get(fallback_font))
}

/// 播放页决定怎么取流要用的信息
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioInfo {
    /// 主音轨的 Matroska CodecID（如 `A_EAC3`）；不是 MKV 或没有音轨时为空
    pub codec: Option<String>,
    /// 这台服务器能不能把音轨转成 AAC（有没有 ffmpeg）
    pub can_transcode: bool,
}

pub async fn audio_info(host: &Host, id: i64) -> AppResult<AudioInfo> {
    let video = media_path(host, id).await?;
    let path = crate::library::fsutil::long_path(&video);
    // 网络盘卡住时不让播放页一直等：读不出来就当作不知道，播放页照旧读原文件
    let codec = match tokio::time::timeout(
        std::time::Duration::from_secs(10),
        tokio::task::spawn_blocking(move || hls::main_audio_codec(&path)),
    )
    .await
    {
        Ok(Ok(Ok(codec))) => codec,
        _ => None,
    };
    Ok(AudioInfo {
        codec,
        can_transcode: crate::audio_transcode::ffmpeg().is_some(),
    })
}

/// 列出一个媒体文件的字幕轨道
pub async fn list_subtitles(host: &Host, id: i64) -> AppResult<Vec<web_subtitles::Track>> {
    let video = media_path(host, id).await?;
    web_subtitles::list(&video).await
}

/// 字幕要用的字体：MKV 附件（相对路径，前端加上媒体地址）与系统里的中文后备字体
pub async fn subtitle_fonts(host: &Host, id: i64) -> AppResult<web_subtitles::SubtitleFonts> {
    let video = media_path(host, id).await?;
    let attachments = web_subtitles::attachments(&host.paths.cache, id, &video)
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
    Ok(web_subtitles::SubtitleFonts { fallback, attachments })
}

/// 播放页的字幕请求（JASSUB 用 fetch 读取）来自应用自己的页面，与媒体服务不同源：
/// 地址里带着随机令牌，放开跨域读取不会让其他网页读到媒体库
#[cfg(feature = "desktop")]
async fn allow_cross_origin(req: Request, next: axum::middleware::Next) -> Response {
    let mut res = next.run(req).await;
    res.headers_mut()
        .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, axum::http::HeaderValue::from_static("*"));
    res
}

/// 桌面版：启动只监听本机的媒体服务，返回它的地址。同一进程只启动一次
#[cfg(feature = "desktop")]
pub fn spawn_local(host: &Host) -> AppResult<&'static str> {
    if let Some(base) = local_base() {
        return Ok(base);
    }
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| AppError::Platform(format!("无法启动本机媒体服务：{e}")))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).map_err(|e| AppError::Platform(format!("无法生成媒体服务令牌：{e}")))?;
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let app = Router::new()
        .nest(&format!("/{token}"), routes::<Host>())
        .layer(axum::middleware::from_fn(allow_cross_origin))
        .with_state(host.clone());
    let cancel = host.cancel_token().clone();
    Host::spawn(async move {
        let listener = match tokio::net::TcpListener::from_std(listener) {
            Ok(l) => l,
            Err(e) => {
                tracing::error!(error = %e, "本机媒体服务启动失败");
                return;
            }
        };
        let serve = axum::serve(listener, app).with_graceful_shutdown(async move { cancel.cancelled().await });
        if let Err(e) = serve.await {
            tracing::error!(error = %e, "本机媒体服务已退出");
        }
    });
    let base = LOCAL_BASE.get_or_init(|| format!("http://127.0.0.1:{port}/{token}"));
    tracing::info!(port, "本机媒体服务已启动");
    Ok(base)
}
