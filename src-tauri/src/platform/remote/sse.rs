//! 远程模式 SSE 事件桥接：订阅 Docker 服务端的 `GET /api/events`，
//! 收到事件后通过回调推送给 Tauri 前端，断线后自动指数退避重连。

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

use super::{COOKIE_NAME, ConnectionState, EVENT_REMOTE_AUTH_REQUIRED, EVENT_REMOTE_RECONNECTED, RemoteClient};

const MIN_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);

pub fn spawn_sse(client: Arc<RemoteClient>, cancel: CancellationToken) {
    crate::core::host::Host::spawn(async move {
        let mut backoff = MIN_BACKOFF;
        let mut connected_once = false;

        loop {
            if cancel.is_cancelled() {
                break;
            }
            let Ok((base, session)) = client.base_and_cookie().await else {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = client.wait_reconnect() => continue,
                }
            };

            let url = format!("{base}/api/events");
            let mut req = client.stream_http().get(&url).header(reqwest::header::ACCEPT, "text/event-stream");
            if let Some(tok) = session {
                req = req.header(reqwest::header::COOKIE, format!("{COOKIE_NAME}={tok}"));
            }

            let resp = tokio::select! {
                _ = cancel.cancelled() => break,
                r = req.send() => r,
            };

            match resp {
                Ok(r) if r.status().is_success() => {
                    backoff = MIN_BACKOFF;
                    if connected_once {
                        // 断线重连后重新探测一次服务端版本（不触发 notify_reconnect，避免打断当前 SSE 流）
                        let _ = client.probe_active_without_notify().await;
                        client.emit(EVENT_REMOTE_RECONNECTED);
                    } else {
                        let ver = client.server_version().await.unwrap_or_default();
                        client.set_state(ConnectionState::Connected { server_version: ver }).await;
                    }
                    connected_once = true;

                    let mut stream = r.bytes_stream();
                    let mut buf = String::new();
                    let mut current_event: Option<String> = None;

                    loop {
                        let chunk = tokio::select! {
                            _ = cancel.cancelled() => return,
                            _ = client.wait_reconnect() => break,
                            item = stream.next() => item,
                        };
                        let Some(item) = chunk else { break };
                        let Ok(bytes) = item else { break };
                        buf.push_str(&String::from_utf8_lossy(&bytes));
                        while let Some(idx) = buf.find('\n') {
                            let line = buf[..idx].trim_end_matches('\r').to_owned();
                            buf.drain(..=idx);
                            if line.is_empty() {
                                if let Some(ev) = current_event.take() {
                                    if !ev.is_empty() {
                                        client.emit(&ev);
                                    }
                                }
                            } else if let Some(ev) = line.strip_prefix("event:") {
                                current_event = Some(ev.trim().to_owned());
                            }
                        }
                    }
                }
                Ok(r) if r.status() == reqwest::StatusCode::UNAUTHORIZED => {
                    let ver = client.server_version().await.unwrap_or_default();
                    client.set_state(ConnectionState::AuthRequired { server_version: ver }).await;
                    client.emit(EVENT_REMOTE_AUTH_REQUIRED);
                    // 等待用户重新登录或切换连接后唤醒，不盲目轮询触发服务端限速
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        _ = client.wait_reconnect() => {
                            backoff = MIN_BACKOFF;
                            continue;
                        }
                    }
                }
                Ok(r) => {
                    tracing::warn!(status = %r.status(), "远程 SSE 连接失败，稍后重试");
                }
                Err(e) => {
                    tracing::warn!(error = %e, "远程 SSE 连接中断，稍后重试");
                }
            }

            if cancel.is_cancelled() {
                break;
            }
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = client.wait_reconnect() => {
                    backoff = MIN_BACKOFF;
                }
                _ = tokio::time::sleep(backoff) => {
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                }
            }
        }
    });
}
