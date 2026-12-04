//! 播放会话：启动 mpv、续播、定期保存进度、播完自动下一集。

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, mpsc};

use super::ipc::{self, MpvEvent};
use super::{LaunchOptions, launch_args, locate};
use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::downloader::runner::EVENT_LIBRARY_CHANGED;
use crate::library::service::{Library, MediaFile};

pub const EVENT_PLAYER_CHANGED: &str = "player-changed";
const SAVE_EVERY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerState {
    pub available: bool,
    pub playing_media_id: Option<i64>,
}

struct Active {
    child: Child,
    media_id: Arc<AtomicI64>,
    /// 事件处理任务：退出时等它把最后的进度写完
    events: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
pub struct Player {
    active: Mutex<Option<Active>>,
    /// 串行化启动：并发的两次播放请求不会互相杀掉对方的播放器
    launching: Mutex<()>,
    counter: AtomicU32,
}

fn display_title(f: &MediaFile) -> String {
    match f.episode {
        Some(ep) => format!("{} · 第 {ep} 集", f.title),
        None => f.title.clone(),
    }
}

impl Player {
    pub async fn state(&self, app: &Host) -> PlayerState {
        let mut guard = self.active.lock().await;
        let alive = match guard.as_mut() {
            Some(a) => a.child.try_wait().ok().flatten().is_none(),
            None => false,
        };
        if !alive {
            *guard = None;
        }
        PlayerState {
            available: locate(app.resource_dir()).is_some(),
            playing_media_id: guard.as_ref().map(|a| a.media_id.load(Ordering::Relaxed)),
        }
    }

    /// 关闭播放器，并等待（最多 3 秒）进度写入完成
    pub async fn stop(&self) {
        if let Some(mut a) = self.active.lock().await.take() {
            let _ = a.child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(3), a.events).await;
        }
    }

    pub async fn play(&self, app: &Host, media_id: i64) -> AppResult<()> {
        let _launching = self.launching.lock().await;
        let state = app;
        let lib = Library { db: &state.db };
        let file = lib.file(media_id).await?;
        let path = std::path::PathBuf::from(&file.path);
        if !path.is_file() {
            return Err(AppError::Platform("文件不存在，可能已被移动或删除".into()));
        }
        let binary = locate(app.resource_dir()).ok_or_else(|| AppError::Platform("未找到播放器组件".into()))?;
        let settings = state.settings.read().await.player.clone();
        // 看完时进度清零；看完后重看中途关闭会留下进度，同样从那里继续
        let start = settings.resume_playback.then_some(file.position).flatten().filter(|p| *p > 5.0);

        self.stop().await;
        let id = self.counter.fetch_add(1, Ordering::Relaxed);
        let ipc_path = ipc::ipc_path(&state.paths.runtime, id);
        let config_dir = state.paths.runtime.join("mpv");
        std::fs::create_dir_all(&config_dir)?;
        #[cfg(not(windows))]
        let _ = std::fs::remove_file(&ipc_path);

        let title = display_title(&file);
        let mut cmd = Command::new(&binary);
        cmd.args(launch_args(&LaunchOptions {
            file: &path,
            title: &title,
            start,
            hardware_decoding: settings.hardware_decoding,
            ipc_path: &ipc_path,
            config_dir: &config_dir,
        }))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
        let child = cmd.spawn().map_err(|e| AppError::Platform(format!("无法启动播放器：{e}")))?;

        let (etx, erx) = mpsc::unbounded_channel();
        let conn = ipc::connect(&ipc_path, etx).await?;
        let current = Arc::new(AtomicI64::new(media_id));
        let events = {
            let (app, current) = (app.clone(), current.clone());
            tokio::spawn(async move { run_events(app, conn, erx, current, settings.auto_play_next).await })
        };
        *self.active.lock().await = Some(Active {
            child,
            media_id: current,
            events,
        });
        app.emit(EVENT_PLAYER_CHANGED);
        tracing::info!(media_id, "开始播放");
        Ok(())
    }
}

async fn run_events(app: Host, conn: ipc::MpvConn, mut events: mpsc::UnboundedReceiver<MpvEvent>, current: Arc<AtomicI64>, auto_next: bool) {
    let lib = Library { db: &app.db };
    let (mut pos, mut dur) = (0.0f64, None::<f64>);
    let mut last_save = Instant::now();

    while let Some(ev) = events.recv().await {
        let id = current.load(Ordering::Relaxed);
        match ev {
            MpvEvent::TimePos(p) => {
                pos = p;
                if last_save.elapsed() >= SAVE_EVERY {
                    last_save = Instant::now();
                    let _ = lib.save_progress(id, pos, dur, false).await;
                }
            }
            MpvEvent::Duration(d) => dur = Some(d),
            MpvEvent::EndFile { eof } => {
                let _ = lib.save_progress(id, pos, dur, eof).await;
                // mpv 以 idle 模式运行，播完后等这里决定：有下一集就加载，否则让它退出
                if eof && auto_next {
                    if let Ok(Some(next)) = lib.next_episode(id).await {
                        if conn.command(json!(["loadfile", next.path])).is_ok() {
                            current.store(next.id, Ordering::Relaxed);
                            (pos, dur) = (0.0, None);
                            let _ = conn.command(json!(["set_property", "force-media-title", display_title(&next)]));
                            app.emit(EVENT_PLAYER_CHANGED);
                            tracing::info!(media_id = next.id, "自动播放下一集");
                            continue;
                        }
                    }
                }
                let _ = conn.command(json!(["quit"]));
                // 进度已在上面写入，之后的断开不再重复保存
                pos = 0.0;
            }
            MpvEvent::Shutdown => break,
        }
    }
    // 连接断开（播放器关闭）时保存最后的位置
    if pos > 0.0 {
        let _ = lib.save_progress(current.load(Ordering::Relaxed), pos, dur, false).await;
    }
    app.emit(EVENT_PLAYER_CHANGED);
    app.emit(EVENT_LIBRARY_CHANGED);
}
