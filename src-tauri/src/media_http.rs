//! 播放页用的媒体 HTTP 路由：服务端版挂在网页服务上（经访问控制），桌面版挂在只监听本机的媒体服务上。
//!
//! - `GET /api/media/{id}`：媒体库文件，支持 Range
//! - `GET /api/media/{id}/hls/{index.m3u8 | init.mp4 | n.m4s}`：MKV 实时转封装成的 HLS（见 [`crate::hls`]），给播不了 MKV 的 WebKit 用
//! - `GET /api/media/{id}/hls-aac/{同上}`：同样的 HLS，但杜比音轨也转成 AAC，给 Chromium 上的 hls.js 用
//! - `GET|HEAD /api/stream/{playback}/{token}/media`：在线播放租约所选文件，只返回已校验的字节（见 [`stream_media`]）
//! - `GET /api/stream/{playback}/{token}/subtitles/{track}`：种子里与视频同名的外挂字幕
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
use crate::online::stream::STREAM_CHUNK;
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

/// 首段只等这么多字节：拿到就发响应头，其余边下边发
const STREAM_FIRST: i64 = 256 << 10;

fn stream_content_type(path: &str) -> &'static str {
    match std::path::Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .as_deref()
    {
        Some("mp4" | "m4v") => "video/mp4",
        Some("mkv") => "video/x-matroska",
        Some("webm") => "video/webm",
        Some("ts" | "m2ts") => "video/mp2t",
        Some("avi") => "video/x-msvideo",
        _ => "application/octet-stream",
    }
}

/// 解析单段 `Range: bytes=a-b`（含后缀形式 `bytes=-n`）。`Ok(None)` 表示整段，`Err` 表示不可满足
fn parse_range(value: Option<&axum::http::HeaderValue>, size: i64) -> Result<Option<(i64, i64)>, ()> {
    let Some(v) = value.and_then(|v| v.to_str().ok()) else { return Ok(None) };
    let Some(spec) = v.trim().strip_prefix("bytes=") else { return Ok(None) };
    // 多段请求只按第一段回应（播放器不会发多段）
    let spec = spec.split(',').next().unwrap_or("").trim();
    let (a, b) = spec.split_once('-').ok_or(())?;
    let (start, end) = if a.is_empty() {
        let n: i64 = b.parse().map_err(|_| ())?;
        if n <= 0 {
            return Err(());
        }
        ((size - n).max(0), size - 1)
    } else {
        let start: i64 = a.parse().map_err(|_| ())?;
        let end = if b.is_empty() {
            size - 1
        } else {
            b.parse::<i64>().map_err(|_| ())?.min(size - 1)
        };
        (start, end)
    };
    if start < 0 || start >= size || end < start {
        return Err(());
    }
    Ok(Some((start, end)))
}

fn retry_later(secs: u32, reason: &'static str) -> Response {
    (
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        [(header::RETRY_AFTER, secs.to_string()), (header::CACHE_CONTROL, "no-store".into())],
        axum::Json(serde_json::json!({ "code": "conflict", "key": reason, "message": "在线资源还在缓冲，请稍候" })),
    )
        .into_response()
}

/// 在线播放的媒体读取：凭租约 ID 与读取凭据访问，只发已通过分片校验的字节。
/// 发响应头之前等首段数据，等不到返回 503 + Retry-After（播放器稍后重试）；发头之后缺数据就等，
/// 超过上限中止连接，由播放器带 Range 重连。不支持的 Range 返回 416
async fn stream_media(State(host): State<Host>, Path((id, token)): Path<(String, String)>, req: Request) -> Response {
    let h = match host.online.authorize(&id, &token).await {
        Ok(h) => h,
        Err(AppError::Localized { key: "streamNotReady", .. }) => return retry_later(2, "streamNotReady"),
        Err(e) => return e.into_response(),
    };
    let size = h.file.size;
    let range = match parse_range(req.headers().get(header::RANGE), size) {
        Ok(r) => r,
        Err(()) => {
            return (
                axum::http::StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{size}"))],
            )
                .into_response();
        }
    };
    let (start, end) = range.unwrap_or((0, size - 1));
    let head = req.method() == axum::http::Method::HEAD;
    let settings = host.settings.read().await.clone();
    if !head && size > 0 {
        match host
            .online
            .wait_range(
                &h,
                start,
                (start + STREAM_FIRST).min(end + 1),
                crate::online::stream::WAIT_BEFORE_HEADERS,
                &settings,
            )
            .await
        {
            Ok(true) => {}
            Ok(false) => return retry_later(3, "streamBuffering"),
            Err(e) => return e.into_response(),
        }
    }
    let mut res = Response::builder()
        .header(header::CONTENT_TYPE, stream_content_type(&h.file.path))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONTENT_LENGTH, (end + 1 - start).max(0).to_string());
    if range.is_some() {
        res = res
            .status(axum::http::StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"));
    }
    if head || size == 0 {
        return res.body(Body::empty()).unwrap_or_else(|_| AppError::NotFound.into_response());
    }
    let online = host.online.clone();
    let state = (online, h, settings, start, end + 1, None::<tokio::fs::File>);
    let body = futures_util::stream::unfold(state, |(online, h, settings, pos, end, file)| async move {
        if pos >= end {
            return None;
        }
        let next = (pos + STREAM_CHUNK).min(end);
        match online.wait_range(&h, pos, next, crate::online::stream::WAIT_IN_BODY, &settings).await {
            Ok(true) => {}
            Ok(false) => {
                return Some((
                    Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "在线资源长时间无数据")),
                    (online, h, settings, end, end, None),
                ));
            }
            Err(e) => return Some((Err(std::io::Error::other(e.to_string())), (online, h, settings, end, end, None))),
        }
        let mut f = match file {
            Some(f) => f,
            None => match tokio::fs::File::open(&h.path).await {
                Ok(f) => f,
                Err(e) => return Some((Err(e), (online, h, settings, end, end, None))),
            },
        };
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let mut buf = vec![0u8; (next - pos) as usize];
        let read = async {
            f.seek(std::io::SeekFrom::Start(pos as u64)).await?;
            f.read_exact(&mut buf).await?;
            Ok::<_, std::io::Error>(())
        }
        .await;
        match read {
            Ok(()) => Some((Ok(axum::body::Bytes::from(buf)), (online, h, settings, next, end, Some(f)))),
            Err(e) => Some((Err(e), (online, h, settings, end, end, None))),
        }
    });
    res.body(Body::from_stream(body)).unwrap_or_else(|_| AppError::NotFound.into_response())
}

async fn stream_subtitle(State(host): State<Host>, Path((id, token, track)): Path<(String, String, String)>) -> Response {
    let h = match host.online.authorize(&id, &token).await {
        Ok(h) => h,
        Err(AppError::Localized { key: "streamNotReady", .. }) => return retry_later(2, "streamNotReady"),
        Err(e) => return e.into_response(),
    };
    let settings = host.settings.read().await.clone();
    match crate::online::stream::read_subtitle(&host.online, &h, &track, &settings).await {
        Ok((text, format)) => ([(header::CONTENT_TYPE, format.content_type()), (header::CACHE_CONTROL, "no-cache")], text).into_response(),
        Err(AppError::Localized { key: "streamNotReady", .. }) => retry_later(3, "streamBuffering"),
        Err(e) => e.into_response(),
    }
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
        .route("/api/stream/{id}/{token}/media", get(stream_media).head(stream_media))
        .route("/api/stream/{id}/{token}/subtitles/{track}", get(stream_subtitle))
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
    #[cfg(not(target_os = "android"))]
    let media_routes = routes::<Host>();
    #[cfg(target_os = "android")]
    let media_routes = Router::new()
        .route("/api/stream/{id}/{token}/media", get(stream_media).head(stream_media))
        .route("/api/stream/{id}/{token}/subtitles/{track}", get(stream_subtitle));
    let app = Router::new()
        .nest(&format!("/{token}"), media_routes)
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

#[cfg(test)]
mod tests {
    use super::parse_range;
    use axum::http::HeaderValue;

    fn r(v: &str, size: i64) -> Result<Option<(i64, i64)>, ()> {
        parse_range(Some(&HeaderValue::from_str(v).unwrap()), size)
    }

    #[test]
    fn range_forms() {
        assert_eq!(parse_range(None, 100), Ok(None));
        assert_eq!(r("bytes=0-", 100), Ok(Some((0, 99))));
        assert_eq!(r("bytes=10-19", 100), Ok(Some((10, 19))));
        assert_eq!(r("bytes=90-500", 100), Ok(Some((90, 99))));
        assert_eq!(r("bytes=-10", 100), Ok(Some((90, 99))));
        assert_eq!(r("bytes=-500", 100), Ok(Some((0, 99))));
        assert_eq!(r("bytes=0-9, 20-29", 100), Ok(Some((0, 9))));
        // 不可满足：起点越界、反向、空后缀
        assert_eq!(r("bytes=100-", 100), Err(()));
        assert_eq!(r("bytes=20-10", 100), Err(()));
        assert_eq!(r("bytes=-0", 100), Err(()));
        assert_eq!(r("bytes=abc", 100), Err(()));
    }
}
