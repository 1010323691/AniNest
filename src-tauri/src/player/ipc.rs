//! mpv JSON IPC（https://mpv.io/manual/master/#json-ipc）：Windows 使用命名管道，其他平台使用 Unix 套接字。

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use super::tracks::{Kind, MpvTrack};
use crate::core::{AppError, AppResult};

pub fn ipc_path(runtime_dir: &std::path::Path, id: u32) -> String {
    if cfg!(windows) {
        format!(r"\\.\pipe\aninest-mpv-{}-{id}", std::process::id())
    } else {
        // Unix 套接字路径有长度上限（macOS 104 字节），数据目录太深时改用系统临时目录
        let name = format!("mpv-{id}.sock");
        let preferred = runtime_dir.join(&name);
        if preferred.as_os_str().len() < 100 {
            preferred.to_string_lossy().into_owned()
        } else {
            std::env::temp_dir()
                .join(format!("aninest-{}-{name}", std::process::id()))
                .to_string_lossy()
                .into_owned()
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MpvEvent {
    TimePos(f64),
    Duration(f64),
    /// 播放结束；`eof` 为真表示自然播完
    EndFile {
        eof: bool,
    },
    Shutdown,
    /// `script-message` 发来的消息（如 Tab 键绑定的「跳过」）
    ClientMessage(String),
    /// 开始加载一个文件
    StartFile,
    /// 文件已打开，轨道齐了
    FileLoaded,
    TrackList(Vec<MpvTrack>),
    /// mpv 有 `secondary-sub-ass-override` 属性（旧版没有，订阅时不会回报）
    SecondaryAssOverride,
    /// 当前选中的字幕 / 音轨变了；`None` 表示没有选中（关闭字幕）
    CurrentTrack(Kind, Option<MpvTrack>),
}

pub fn parse_event(line: &str) -> Option<MpvEvent> {
    let v: Value = serde_json::from_str(line).ok()?;
    match v.get("event")?.as_str()? {
        "property-change" => {
            let data = v.get("data");
            match v.get("name")?.as_str()? {
                "time-pos" => Some(MpvEvent::TimePos(data?.as_f64()?)),
                "duration" => Some(MpvEvent::Duration(data?.as_f64()?)),
                "track-list" => Some(MpvEvent::TrackList(serde_json::from_value(data?.clone()).ok()?)),
                // 没有选中轨道时属性不可用，事件里没有 data
                "current-tracks/sub" => Some(MpvEvent::CurrentTrack(Kind::Sub, data.and_then(|d| serde_json::from_value(d.clone()).ok()))),
                "current-tracks/audio" => Some(MpvEvent::CurrentTrack(Kind::Audio, data.and_then(|d| serde_json::from_value(d.clone()).ok()))),
                "secondary-sub-ass-override" => data.map(|_| MpvEvent::SecondaryAssOverride),
                _ => None,
            }
        }
        "start-file" => Some(MpvEvent::StartFile),
        "file-loaded" => Some(MpvEvent::FileLoaded),
        "end-file" => Some(MpvEvent::EndFile {
            eof: v.get("reason").and_then(Value::as_str) == Some("eof"),
        }),
        "shutdown" => Some(MpvEvent::Shutdown),
        "client-message" => Some(MpvEvent::ClientMessage(v.get("args")?.get(0)?.as_str()?.to_owned())),
        _ => None,
    }
}

#[derive(Clone)]
pub struct MpvConn {
    tx: mpsc::UnboundedSender<String>,
}

impl MpvConn {
    pub fn command(&self, args: Value) -> AppResult<()> {
        let line = format!("{}\n", json!({ "command": args }));
        self.tx.send(line).map_err(|_| AppError::Platform("播放器已关闭".into()))
    }
}

/// 建立连接：返回命令发送端，事件通过 `events` 送出；连接断开时通道关闭。
pub fn attach<S>(stream: S, events: mpsc::UnboundedSender<MpvEvent>) -> MpvConn
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (read, mut write) = tokio::io::split(stream);
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if write.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        let mut lines = BufReader::new(read).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(ev) = parse_event(&line)
                && events.send(ev).is_err()
            {
                break;
            }
        }
    });
    let conn = MpvConn { tx };
    let _ = conn.command(json!(["observe_property", 1, "time-pos"]));
    let _ = conn.command(json!(["observe_property", 2, "duration"]));
    let _ = conn.command(json!(["observe_property", 3, "track-list"]));
    let _ = conn.command(json!(["observe_property", 4, "current-tracks/sub"]));
    let _ = conn.command(json!(["observe_property", 5, "current-tracks/audio"]));
    // 弹幕副字幕依赖这个属性：订阅后有回报才说明支持
    let _ = conn.command(json!(["observe_property", 6, "secondary-sub-ass-override"]));
    conn
}

/// 连接 mpv 的 IPC 端点（mpv 启动后才创建，因此带重试）。
pub async fn connect(path: &str, events: mpsc::UnboundedSender<MpvEvent>) -> AppResult<MpvConn> {
    let mut last = None;
    for _ in 0..50 {
        #[cfg(windows)]
        let r = tokio::net::windows::named_pipe::ClientOptions::new().open(path);
        #[cfg(not(windows))]
        let r = tokio::net::UnixStream::connect(path).await;
        match r {
            Ok(s) => return Ok(attach(s, events)),
            Err(e) => last = Some(e),
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Err(AppError::Platform(format!(
        "无法连接播放器：{}",
        last.map(|e| e.to_string()).unwrap_or_default()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_events() {
        assert_eq!(
            parse_event(r#"{"event":"property-change","id":1,"name":"time-pos","data":12.5}"#),
            Some(MpvEvent::TimePos(12.5))
        );
        assert_eq!(
            parse_event(r#"{"event":"property-change","id":2,"name":"duration","data":1420.0}"#),
            Some(MpvEvent::Duration(1420.0))
        );
        assert_eq!(parse_event(r#"{"event":"end-file","reason":"eof"}"#), Some(MpvEvent::EndFile { eof: true }));
        assert_eq!(parse_event(r#"{"event":"end-file","reason":"quit"}"#), Some(MpvEvent::EndFile { eof: false }));
        assert_eq!(
            parse_event(r#"{"event":"client-message","args":["aninest-skip"]}"#),
            Some(MpvEvent::ClientMessage("aninest-skip".into()))
        );
        assert_eq!(parse_event(r#"{"event":"property-change","name":"time-pos","data":null}"#), None);
        assert_eq!(parse_event(r#"{"data":null,"error":"success","request_id":0}"#), None);
        assert_eq!(parse_event(r#"{"event":"start-file","playlist_entry_id":2}"#), Some(MpvEvent::StartFile));
        assert_eq!(
            parse_event(r#"{"event":"property-change","id":4,"name":"current-tracks/sub"}"#),
            Some(MpvEvent::CurrentTrack(Kind::Sub, None)),
            "关闭字幕时没有 data"
        );
        assert!(matches!(
            parse_event(r#"{"event":"property-change","id":6,"name":"secondary-sub-ass-override","data":"strip"}"#),
            Some(MpvEvent::SecondaryAssOverride)
        ));
        assert!(parse_event(r#"{"event":"property-change","id":6,"name":"secondary-sub-ass-override"}"#).is_none());
        let Some(MpvEvent::TrackList(list)) = parse_event(
            r#"{"event":"property-change","id":3,"name":"track-list","data":[{"id":1,"type":"video","selected":true},{"id":2,"type":"sub","title":"简日双语","external":false,"codec":"ass"}]}"#,
        ) else {
            panic!("track-list");
        };
        assert_eq!((list.len(), list[1].title.as_deref()), (2, Some("简日双语")));
    }

    #[tokio::test]
    async fn round_trips_over_duplex() {
        let (client, server) = tokio::io::duplex(4096);
        let (etx, mut erx) = mpsc::unbounded_channel();
        let conn = attach(client, etx);
        let (sr, mut sw) = tokio::io::split(server);
        let mut lines = BufReader::new(sr).lines();
        assert!(lines.next_line().await.expect("io").expect("line").contains("observe_property"));
        assert!(lines.next_line().await.expect("io").expect("line").contains("duration"));
        for _ in 0..4 {
            assert!(lines.next_line().await.expect("io").expect("line").contains("observe_property"));
        }
        conn.command(json!(["loadfile", "/a.mkv"])).expect("send");
        assert!(lines.next_line().await.expect("io").expect("line").contains("loadfile"));
        sw.write_all(b"{\"event\":\"end-file\",\"reason\":\"eof\"}\n").await.expect("write");
        assert_eq!(erx.recv().await, Some(MpvEvent::EndFile { eof: true }));
    }
}
