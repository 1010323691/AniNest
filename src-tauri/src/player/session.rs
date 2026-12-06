//! 播放会话：启动 mpv、续播、定期保存进度、播完自动下一集。

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, mpsc};

use super::ipc::{self, MpvEvent};
use super::skip::{SkipAction, SkipKind, Skipper};
use super::tracks::{self, Choice, Kind, MpvTrack};
use super::{LaunchOptions, default_screenshot_dir, enhance, launch_args, locate};
use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::downloader::runner::EVENT_LIBRARY_CHANGED;
use crate::library::service::{Library, MediaFile};

pub const EVENT_PLAYER_CHANGED: &str = "player-changed";
/// Tab 键发出的「跳过片头片尾」消息（写在播放器专用配置目录的 input.conf 里）
const SKIP_MESSAGE: &str = "aninest-skip";
/// `>` / `<` 键：同一部番的下一集 / 上一集（播放器里只加载了一个文件，mpv 自带的播放列表切换不起作用）
const NEXT_MESSAGE: &str = "aninest-next";
const PREV_MESSAGE: &str = "aninest-prev";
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
    /// 插帧运行环境的安装状态
    pub runtime: enhance::Runtime,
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
            available: locate(app.resource_dir()).or_else(|| enhance::bundled_mpv(&app.paths.root)).is_some(),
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
        let (settings, prefer_traditional) = {
            let all = state.settings.read().await;
            (
                all.player.clone(),
                all.subscription.subtitle_language == crate::config::SubtitleLanguage::ZhHant,
            )
        };
        // 看完时进度清零；看完后重看中途关闭会留下进度，同样从那里继续
        let start = settings.resume_playback.then_some(file.position).flatten().filter(|p| *p > 5.0);

        self.stop().await;
        let id = self.counter.fetch_add(1, Ordering::Relaxed);
        let ipc_path = ipc::ipc_path(&state.paths.runtime, id);
        let config_dir = state.paths.runtime.join("mpv");
        std::fs::create_dir_all(&config_dir)?;
        std::fs::write(
            config_dir.join("input.conf"),
            format!("TAB script-message {SKIP_MESSAGE}\n> script-message {NEXT_MESSAGE}\n< script-message {PREV_MESSAGE}\n"),
        )?;
        let screenshot_dir = default_screenshot_dir().filter(|d| std::fs::create_dir_all(d).is_ok());
        #[cfg(not(windows))]
        let _ = std::fs::remove_file(&ipc_path);

        // 画质增强准备失败（写不了着色器或脚本）不影响播放：本次不开增强
        let enhance = enhance::prepare(&settings, &config_dir, &state.paths.root).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "画质增强准备失败，本次不启用");
            enhance::Launch::default()
        });

        // 开插帧时 macOS 改用组件里带 VapourSynth 支持的 mpv；用户没装 mpv 时也用它兜底
        let binary = enhance
            .binary
            .clone()
            .or_else(|| locate(app.resource_dir()))
            .or_else(|| enhance::bundled_mpv(&state.paths.root))
            .ok_or_else(|| AppError::Platform("未找到播放器组件".into()))?;
        let title = display_title(&file);
        let mut cmd = Command::new(&binary);
        cmd.args(launch_args(&LaunchOptions {
            file: &path,
            title: &title,
            start,
            hardware_decoding: settings.hardware_decoding,
            ipc_path: &ipc_path,
            config_dir: &config_dir,
            screenshot_dir: screenshot_dir.as_deref(),
            prefer_traditional,
            copy_back: enhance.copy_back,
            extra: &enhance.args,
        }))
        .envs(enhance.env.iter().map(|(k, v)| (*k, v)))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
        let child = cmd.spawn().map_err(|e| AppError::Platform(format!("无法启动播放器：{e}")))?;

        let (etx, erx) = mpsc::unbounded_channel();
        let conn = ipc::connect(&ipc_path, etx).await?;
        if let Some(text) = enhance.notice {
            let _ = conn.command(json!(["show-text", text, 5000]));
        }
        let current = Arc::new(AtomicI64::new(media_id));
        let events = {
            let (app, current) = (app.clone(), current.clone());
            tokio::spawn(async move { run_events(app, conn, erx, current, settings).await })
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

fn skip_label(kind: SkipKind, done: bool) -> &'static str {
    match (kind, done) {
        (SkipKind::Op, false) => "按 Tab 跳过片头",
        (SkipKind::Ed, false) => "按 Tab 跳过片尾",
        (SkipKind::Op, true) => "已跳过片头",
        (SkipKind::Ed, true) => "已跳过片尾",
    }
}

/// 切到同一部番的另一集：设好续播位置（`start` 是全局选项，不重设会沿用上一个文件的）后加载
fn load_episode(conn: &ipc::MpvConn, f: &MediaFile, resume: bool) -> bool {
    let start = resume
        .then_some(f.position)
        .flatten()
        .filter(|p| *p > 5.0)
        .map_or_else(|| "none".to_owned(), |p| format!("{p:.1}"));
    let _ = conn.command(json!(["set_property", "start", start]));
    if conn.command(json!(["loadfile", f.path])).is_err() {
        return false;
    }
    let _ = conn.command(json!(["set_property", "force-media-title", display_title(f)]));
    true
}

fn video_stem(f: &MediaFile) -> String {
    std::path::Path::new(&f.path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 当前文件的字幕 / 音轨记忆状态：文件打开且轨道列表到齐后套用一次，之后用户的切换才记下来
#[derive(Default)]
struct TrackMemory {
    key: String,
    stem: String,
    list: Option<Vec<MpvTrack>>,
    loaded: bool,
    applied: bool,
}

impl TrackMemory {
    fn for_file(f: &MediaFile) -> Self {
        Self {
            key: tracks::series_key(f),
            stem: video_stem(f),
            ..Self::default()
        }
    }

    async fn apply_if_ready(&mut self, db: &sqlx::SqlitePool, conn: &ipc::MpvConn) {
        let Some(list) = self.list.as_ref().filter(|_| self.loaded && !self.applied) else {
            return;
        };
        self.applied = true;
        let Ok((sub, audio)) = tracks::load(db, &self.key).await else { return };
        for (kind, choice) in [(Kind::Sub, sub), (Kind::Audio, audio)] {
            let Some(choice) = choice else { continue };
            let Some(target) = tracks::pick(list, kind, &choice, &self.stem) else {
                continue;
            };
            let kind_name = if kind == Kind::Sub { "sub" } else { "audio" };
            let current = list.iter().find(|t| t.kind == kind_name && t.selected).map(|t| t.id);
            if current != target {
                let value = target.map_or_else(|| json!("no"), |id| json!(id));
                let _ = conn.command(json!(["set_property", kind.property(), value]));
            }
        }
    }
}

async fn run_events(
    app: Host,
    conn: ipc::MpvConn,
    mut events: mpsc::UnboundedReceiver<MpvEvent>,
    current: Arc<AtomicI64>,
    settings: crate::config::PlayerSettings,
) {
    let lib = Library { db: &app.db };
    let (mut pos, mut dur) = (0.0f64, None::<f64>);
    let mut last_save = Instant::now();
    // 片头片尾：拿到时长后在后台查询（不阻塞进度保存），结果按文件 ID 认领
    let (skip_tx, mut skip_rx) = mpsc::unbounded_channel::<(i64, crate::providers::aniskip::SkipTimes)>();
    let mut skip_queried = None::<i64>;
    let mut skipper = Skipper::default();
    // 手动切集后：旧文件随后的 end-file（reason=stop）不当作播放结束；新文件的时长到来之前的进度属于旧文件，不记
    let (mut skip_end, mut stale_time) = (false, false);
    let mut memory = match lib.file(current.load(Ordering::Relaxed)).await {
        Ok(f) => TrackMemory::for_file(&f),
        Err(_) => TrackMemory::default(),
    };

    loop {
        let ev = tokio::select! {
            ev = events.recv() => match ev { Some(ev) => ev, None => break },
            Some((media, times)) = skip_rx.recv() => {
                if media == current.load(Ordering::Relaxed) {
                    skipper = Skipper::new(times);
                }
                continue;
            }
        };
        let id = current.load(Ordering::Relaxed);
        match ev {
            MpvEvent::TimePos(_) if stale_time => {}
            MpvEvent::TimePos(p) => {
                pos = p;
                if last_save.elapsed() >= SAVE_EVERY {
                    last_save = Instant::now();
                    let _ = lib.save_progress(id, pos, dur, false).await;
                }
                match skipper.on_time(p, settings.auto_skip) {
                    Some(SkipAction::Hint(kind)) => {
                        let _ = conn.command(json!(["show-text", skip_label(kind, false), 5000]));
                    }
                    Some(SkipAction::Skip(kind, end)) => {
                        let _ = conn.command(json!(["seek", end, "absolute"]));
                        let _ = conn.command(json!(["show-text", skip_label(kind, true), 2000]));
                    }
                    None => {}
                }
            }
            MpvEvent::ClientMessage(m) if m == SKIP_MESSAGE => {
                if let Some((kind, end)) = skipper.skip_now() {
                    let _ = conn.command(json!(["seek", end, "absolute"]));
                    let _ = conn.command(json!(["show-text", skip_label(kind, true), 2000]));
                }
            }
            MpvEvent::ClientMessage(m) if m == NEXT_MESSAGE || m == PREV_MESSAGE => {
                let forward = m == NEXT_MESSAGE;
                match lib.adjacent_episode(id, forward).await {
                    Ok(Some(target)) => {
                        if pos > 0.0 {
                            let _ = lib.save_progress(id, pos, dur, false).await;
                        }
                        if load_episode(&conn, &target, settings.resume_playback) {
                            current.store(target.id, Ordering::Relaxed);
                            (pos, dur) = (0.0, None);
                            (skip_end, stale_time) = (true, true);
                            memory = TrackMemory::for_file(&target);
                            app.emit(EVENT_PLAYER_CHANGED);
                            app.emit(EVENT_LIBRARY_CHANGED);
                            tracing::info!(media_id = target.id, forward, "手动切集");
                        }
                    }
                    _ => {
                        let text = if forward { "已经是最后一集" } else { "已经是第一集" };
                        let _ = conn.command(json!(["show-text", text, 2000]));
                    }
                }
            }
            MpvEvent::ClientMessage(_) => {}
            MpvEvent::Duration(d) => {
                dur = Some(d);
                stale_time = false;
                if skip_queried != Some(id) {
                    skip_queried = Some(id);
                    skipper = Skipper::default();
                    let (app, tx) = (app.clone(), skip_tx.clone());
                    tokio::spawn(async move {
                        if let Ok(times) = super::skip::skip_times(&app, id, d).await {
                            let _ = tx.send((id, times));
                        }
                    });
                }
            }
            MpvEvent::StartFile => {
                memory.list = None;
                memory.loaded = false;
                memory.applied = false;
            }
            MpvEvent::FileLoaded => {
                memory.loaded = true;
                memory.apply_if_ready(&app.db, &conn).await;
            }
            MpvEvent::TrackList(list) => {
                memory.list = Some(list);
                memory.apply_if_ready(&app.db, &conn).await;
            }
            MpvEvent::CurrentTrack(kind, track) => {
                // 只在套用过记忆之后记录：加载时 mpv 自动选的默认轨道不覆盖用户上次的选择
                if memory.applied && !memory.key.is_empty() && !(kind == Kind::Audio && track.is_none()) {
                    let _ = tracks::save(&app.db, &memory.key, kind, &Choice::of(track.as_ref(), &memory.stem)).await;
                }
            }
            MpvEvent::EndFile { eof: false } if skip_end => skip_end = false,
            MpvEvent::EndFile { eof } => {
                let _ = lib.save_progress(id, pos, dur, eof).await;
                // mpv 以 idle 模式运行，播完后等这里决定：有下一集就加载，否则让它退出
                if eof && settings.auto_play_next {
                    if let Ok(Some(next)) = lib.next_episode(id).await {
                        // 连播的下一集从头开始（看过一半的除外，且遵循续播设置）
                        if load_episode(&conn, &next, settings.resume_playback) {
                            current.store(next.id, Ordering::Relaxed);
                            (pos, dur) = (0.0, None);
                            stale_time = true;
                            memory = TrackMemory::for_file(&next);
                            app.emit(EVENT_PLAYER_CHANGED);
                            app.emit(EVENT_LIBRARY_CHANGED);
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
