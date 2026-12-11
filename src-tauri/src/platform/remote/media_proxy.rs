//! 远程模式本机轻量媒体代理：监听 `127.0.0.1:0/{random_token}`，
//! 仅流式转发媒体、HLS、字幕与字体白名单路径到 Docker 服务端并注入会话 Cookie，
//! 既遵守 Tauri 严格 CSP，又不向前端 JS 暴露敏感凭据。

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tokio_util::sync::CancellationToken;

use super::{COOKIE_NAME, RemoteClient};
use crate::core::{AppError, AppResult};

const FORWARD_REQ_HEADERS: &[header::HeaderName] = &[header::RANGE, header::IF_RANGE, header::IF_NONE_MATCH, header::ACCEPT];
const FORWARD_RES_HEADERS: &[header::HeaderName] = &[
    header::CONTENT_TYPE,
    header::CONTENT_LENGTH,
    header::CONTENT_RANGE,
    header::ACCEPT_RANGES,
    header::CACHE_CONTROL,
    header::ETAG,
    header::LAST_MODIFIED,
    header::RETRY_AFTER,
];

async fn proxy_get(client: &RemoteClient, remote_path: &str, req: Request) -> Response {
    let Ok((base, session)) = client.base_and_cookie().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let method = if req.method() == axum::http::Method::HEAD {
        reqwest::Method::HEAD
    } else {
        reqwest::Method::GET
    };
    let mut out = client.stream_http().request(method, format!("{base}{remote_path}"));
    if let Some(tok) = session {
        out = out.header(reqwest::header::COOKIE, format!("{COOKIE_NAME}={tok}"));
    }
    for name in FORWARD_REQ_HEADERS {
        if let Some(v) = req.headers().get(name)
            && let Ok(s) = v.to_str()
        {
            out = out.header(name.as_str(), s);
        }
    }
    let res = match out.send().await {
        Ok(r) => r,
        Err(e) => {
            // 在线播放路径含读取凭据，错误及 URL 均不能原样写入日志。
            tracing::warn!(connect = e.is_connect(), timeout = e.is_timeout(), "远程媒体代理请求失败");
            return StatusCode::BAD_GATEWAY.into_response();
        }
    };
    let status = StatusCode::from_u16(res.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut builder = Response::builder().status(status);
    for name in FORWARD_RES_HEADERS {
        if let Some(v) = res.headers().get(name.as_str())
            && let Ok(hv) = HeaderValue::from_bytes(v.as_bytes())
        {
            builder = builder.header(name, hv);
        }
    }
    builder = builder.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    let body = Body::from_stream(res.bytes_stream());
    builder.body(body).unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn media(State(client): State<Arc<RemoteClient>>, Path(id): Path<i64>, req: Request) -> Response {
    proxy_get(&client, &format!("/api/media/{id}"), req).await
}

const PATH_SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}')
    .add(b'\\');

async fn hls_file(State(client): State<Arc<RemoteClient>>, Path((id, name)): Path<(i64, String)>, req: Request) -> Response {
    let encoded = percent_encoding::utf8_percent_encode(&name, PATH_SEGMENT);
    proxy_get(&client, &format!("/api/media/{id}/hls/{encoded}"), req).await
}

async fn hls_aac_file(State(client): State<Arc<RemoteClient>>, Path((id, name)): Path<(i64, String)>, req: Request) -> Response {
    let encoded = percent_encoding::utf8_percent_encode(&name, PATH_SEGMENT);
    proxy_get(&client, &format!("/api/media/{id}/hls-aac/{encoded}"), req).await
}

async fn subtitle(State(client): State<Arc<RemoteClient>>, Path((id, track)): Path<(i64, String)>, req: Request) -> Response {
    let encoded = percent_encoding::utf8_percent_encode(&track, PATH_SEGMENT);
    proxy_get(&client, &format!("/api/media/{id}/subtitles/{encoded}"), req).await
}

async fn attachment_font(State(client): State<Arc<RemoteClient>>, Path((id, name)): Path<(i64, String)>, req: Request) -> Response {
    let encoded = percent_encoding::utf8_percent_encode(&name, PATH_SEGMENT);
    proxy_get(&client, &format!("/api/media/{id}/fonts/{encoded}"), req).await
}

/// 在线播放租约：ID 与凭据只含十六进制字符，原样转发（含 HEAD、Range 与 503 的 Retry-After）
async fn stream_media(State(client): State<Arc<RemoteClient>>, Path((id, token)): Path<(String, String)>, req: Request) -> Response {
    if !is_hex(&id) || !is_hex(&token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    proxy_get(&client, &format!("/api/stream/{id}/{token}/media"), req).await
}

async fn stream_subtitle(State(client): State<Arc<RemoteClient>>, Path((id, token, track)): Path<(String, String, String)>, req: Request) -> Response {
    if !is_hex(&id) || !is_hex(&token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let encoded = percent_encoding::utf8_percent_encode(&track, PATH_SEGMENT);
    proxy_get(&client, &format!("/api/stream/{id}/{token}/subtitles/{encoded}"), req).await
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

async fn fallback_font(State(client): State<Arc<RemoteClient>>, req: Request) -> Response {
    proxy_get(&client, "/api/fonts/fallback", req).await
}

/// 启动远程模式本机媒体代理，返回 `http://127.0.0.1:{port}/{token}`
pub fn spawn_media_proxy(client: Arc<RemoteClient>, cancel: CancellationToken) -> AppResult<String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| AppError::Platform(format!("无法启动本机媒体代理：{e}")))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).map_err(|e| AppError::Platform(format!("无法生成媒体代理令牌：{e}")))?;
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();

    let routes = Router::new()
        .route("/api/media/{id}", get(media))
        .route("/api/media/{id}/hls/{name}", get(hls_file))
        .route("/api/media/{id}/hls-aac/{name}", get(hls_aac_file))
        .route("/api/media/{id}/subtitles/{track}", get(subtitle))
        .route("/api/media/{id}/fonts/{name}", get(attachment_font))
        .route("/api/fonts/fallback", get(fallback_font))
        .route("/api/stream/{id}/{token}/media", get(stream_media).head(stream_media))
        .route("/api/stream/{id}/{token}/subtitles/{track}", get(stream_subtitle))
        .with_state(client);

    let app = Router::new().nest(&format!("/{token}"), routes);
    crate::core::host::Host::spawn(async move {
        let listener = match tokio::net::TcpListener::from_std(listener) {
            Ok(l) => l,
            Err(e) => {
                tracing::error!(error = %e, "本机媒体代理启动失败");
                return;
            }
        };
        let serve = axum::serve(listener, app).with_graceful_shutdown(async move { cancel.cancelled().await });
        if let Err(e) = serve.await {
            tracing::error!(error = %e, "本机媒体代理已退出");
        }
    });
    tracing::info!(port, "远程模式本机媒体代理已启动");
    Ok(format!("http://127.0.0.1:{port}/{token}"))
}
