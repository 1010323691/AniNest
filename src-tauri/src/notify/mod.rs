//! 通知：业务代码只管 [`emit`] 一个 [`Event`]，由后台的通知循环按设置过滤、去重，推送到启用的渠道
//! （桌面系统通知、Telegram、Bark，见 [`channels`]）。
//!
//! - `emit` 不阻塞、不报错：通知循环没启动（测试、启动早期）时直接丢弃
//! - 推送失败只记日志，不影响下载与整理；设置页的「测试」按钮走 [`test`]，把错误原样告诉用户
//! - 开播提醒不做（ADR 0006）；这里只通知已经发生的结果：入库、失败、磁盘不足、缺集、新版本

pub mod channels;
pub mod missing;

use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::config::{Language, NotificationEvents, NotificationSettings};
use crate::core::host::Host;
use crate::core::{AppError, AppResult};

/// 磁盘空间不足的提醒间隔：派发每轮都会检查空间，不能每次都推送
const DISK_LOW_COOLDOWN: Duration = Duration::from_secs(6 * 3600);
/// 服务端版后台检查新版本的间隔（桌面版由界面检查）
#[cfg(feature = "server")]
const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(12 * 3600);

/// 可通知的事件
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Event {
    /// 新集下载完成并整理入库
    #[serde(rename_all = "camelCase")]
    LibraryAdded { anime: String, episode: Option<i64> },
    /// 下载彻底失败：需要用户处理（重试或换版本）
    #[serde(rename_all = "camelCase")]
    DownloadFailed {
        task_id: i64,
        anime: String,
        episode: Option<i64>,
        reason: String,
    },
    /// 磁盘空间不足，排队任务无法开始
    #[serde(rename_all = "camelCase")]
    DiskLow { free_mb: u64 },
    /// 缺集提醒：已放送但一直没有可用资源的集（供订阅检查调用的钩子）
    #[serde(rename_all = "camelCase")]
    EpisodeMissing { anime: String, episodes: Vec<i64> },
    /// 有新版本
    #[serde(rename_all = "camelCase")]
    UpdateAvailable { version: String },
    /// 设置页的测试消息
    Test,
}

/// 推送给各渠道的成品消息
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// 事件类型
    pub kind: &'static str,
    pub title: String,
    pub body: String,
}

fn episode_label(lang: Language, ep: Option<i64>) -> String {
    match (lang, ep) {
        (Language::ZhCn, Some(e)) => format!(" 第 {e} 集"),
        (Language::EnUs, Some(e)) => format!(" Ep {e}"),
        (_, None) => String::new(),
    }
}

impl Event {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::LibraryAdded { .. } => "libraryAdded",
            Self::DownloadFailed { .. } => "downloadFailed",
            Self::DiskLow { .. } => "diskLow",
            Self::EpisodeMissing { .. } => "episodeMissing",
            Self::UpdateAvailable { .. } => "updateAvailable",
            Self::Test => "test",
        }
    }

    /// 该事件在设置里是否打开（测试消息总是发送）
    fn enabled(&self, events: &NotificationEvents) -> bool {
        match self {
            Self::LibraryAdded { .. } => events.library_added,
            Self::DownloadFailed { .. } => events.download_failed,
            Self::DiskLow { .. } => events.disk_low,
            Self::EpisodeMissing { .. } => events.episode_missing,
            Self::UpdateAvailable { .. } => events.update_available,
            Self::Test => true,
        }
    }

    pub fn message(&self, lang: Language) -> Message {
        let zh = lang == Language::ZhCn;
        let (title, body) = match self {
            Self::LibraryAdded { anime, episode } => (
                if zh { "新集已入库".to_owned() } else { "New episode ready".to_owned() },
                format!("{anime}{}", episode_label(lang, *episode)),
            ),
            Self::DownloadFailed { anime, episode, reason, .. } => (
                if zh { "下载失败".to_owned() } else { "Download failed".to_owned() },
                format!("{anime}{}\n{reason}", episode_label(lang, *episode)),
            ),
            Self::DiskLow { free_mb } => (
                if zh { "磁盘空间不足".to_owned() } else { "Low disk space".to_owned() },
                if zh {
                    format!("下载目录所在磁盘仅剩 {free_mb} MB，新任务已暂停排队")
                } else {
                    format!("Only {free_mb} MB left on the download disk; new downloads are on hold")
                },
            ),
            Self::EpisodeMissing { anime, episodes } => {
                let list = episodes.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
                (
                    if zh { "缺集提醒".to_owned() } else { "Missing episodes".to_owned() },
                    if zh {
                        format!("{anime} 第 {list} 集已放送，仍没有可用资源")
                    } else {
                        format!("{anime}: episode {list} aired but no release is available yet")
                    },
                )
            }
            Self::UpdateAvailable { version } => (
                if zh { "发现新版本".to_owned() } else { "Update available".to_owned() },
                if zh {
                    format!("AniNest {version} 已发布，打开应用即可更新")
                } else {
                    format!("AniNest {version} is out. Open the app to update")
                },
            ),
            Self::Test => (
                if zh {
                    "AniNest 测试通知".to_owned()
                } else {
                    "AniNest test notification".to_owned()
                },
                if zh {
                    "收到这条消息说明通知设置正确".to_owned()
                } else {
                    "If you can read this, notifications work".to_owned()
                },
            ),
        };
        Message {
            kind: self.kind(),
            title,
            body,
        }
    }
}

static TX: OnceLock<mpsc::UnboundedSender<Event>> = OnceLock::new();

/// 发出通知事件：立即返回，由后台通知循环推送
pub fn emit(event: Event) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(event);
    }
}

/// 缺集提醒钩子：发现已放送却一直没有资源的集时调用（默认检查见 [`missing`]）
pub fn episode_missing(anime: impl Into<String>, episodes: Vec<i64>) {
    if !episodes.is_empty() {
        emit(Event::EpisodeMissing { anime: anime.into(), episodes });
    }
}

/// 进程内去重：同一下载任务的失败只提醒一次，磁盘空间不足按间隔提醒
#[derive(Default)]
struct Dedupe {
    failed: HashSet<i64>,
    disk_low_at: Option<Instant>,
}

impl Dedupe {
    fn admit(&mut self, event: &Event, now: Instant) -> bool {
        match event {
            Event::DownloadFailed { task_id, .. } => self.failed.insert(*task_id),
            Event::DiskLow { .. } => {
                if self.disk_low_at.is_some_and(|t| now.duration_since(t) < DISK_LOW_COOLDOWN) {
                    return false;
                }
                self.disk_low_at = Some(now);
                true
            }
            _ => true,
        }
    }
}

/// 启动通知循环（应用退出时随取消令牌停止）
pub fn spawn(host: Host) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    if TX.set(tx).is_err() {
        return;
    }
    let cancel = host.cancel_token().clone();
    let h = host.clone();
    Host::spawn(async move {
        let mut dedupe = Dedupe::default();
        loop {
            let event = tokio::select! {
                e = rx.recv() => match e { Some(e) => e, None => break },
                _ = cancel.cancelled() => break,
            };
            if !dedupe.admit(&event, Instant::now()) {
                continue;
            }
            deliver(&h, &event).await;
        }
    });
    #[cfg(feature = "server")]
    spawn_update_checker(host);
}

/// 服务端版没人打开网页时也要能收到新版本提醒：后台定期检查（检查本身会发出事件）
#[cfg(feature = "server")]
fn spawn_update_checker(host: Host) {
    Host::spawn(async move {
        let cancel = host.cancel_token().clone();
        // 启动后稍等，避开首屏与订阅刷新
        let mut wait = Duration::from_secs(10 * 60);
        loop {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = cancel.cancelled() => break,
            }
            wait = UPDATE_CHECK_INTERVAL;
            if !host.settings.read().await.notification.events.update_available {
                continue;
            }
            if let Err(e) = crate::server_update::check(&host).await {
                tracing::debug!(error = %e, "后台检查新版本失败");
            }
        }
    });
}

fn update_version_key(channel: Channel) -> String {
    format!("notify.updateVersion.{}", field_name(channel))
}

async fn update_already_delivered(host: &Host, channel: Channel, version: &str) -> bool {
    sqlx::query_scalar::<_, String>("SELECT value FROM app_settings WHERE key = ?")
        .bind(update_version_key(channel))
        .fetch_optional(&host.db)
        .await
        .is_ok_and(|value| value.as_deref() == Some(version))
}

async fn mark_update_delivered(host: &Host, channel: Channel, version: &str) {
    if let Err(e) =
        sqlx::query("INSERT INTO app_settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP")
            .bind(update_version_key(channel))
            .bind(version)
            .execute(&host.db)
            .await
    {
        tracing::warn!(error = %e, ?channel, "无法记录更新通知的投递结果");
    }
}

/// 按设置推送到全部启用的渠道；各渠道互不影响
async fn deliver(host: &Host, event: &Event) {
    let (n, lang) = {
        let s = host.settings.read().await;
        (s.notification.clone(), s.general.language)
    };
    if !event.enabled(&n.events) {
        return;
    }
    let msg = event.message(lang);
    let targets: Vec<Channel> = Channel::ALL.iter().copied().filter(|c| c.enabled(&n) && c.configured(&n)).collect();
    if targets.is_empty() {
        return;
    }
    // 各渠道同时发送，慢的渠道不拖住其他渠道
    let version = match event {
        Event::UpdateAvailable { version } => Some(version.as_str()),
        _ => None,
    };
    let mut set = tokio::task::JoinSet::new();
    for channel in targets {
        if let Some(version) = version
            && update_already_delivered(host, channel, version).await
        {
            continue;
        }
        let (host, n, msg) = (host.clone(), n.clone(), msg.clone());
        set.spawn(async move { (channel, channels::send(&host, &n, channel, &msg).await) });
    }
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok((channel, Ok(()))) => {
                if let Some(version) = version {
                    mark_update_delivered(host, channel, version).await;
                }
                tracing::debug!(?channel, kind = msg.kind, "通知已推送");
            }
            Ok((channel, Err(e))) => tracing::warn!(?channel, kind = msg.kind, error = %e, "推送通知失败"),
            Err(e) => tracing::warn!(error = %e, "推送通知任务异常结束"),
        }
    }
}

/// 推送渠道
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Channel {
    System,
    Telegram,
    Bark,
}

impl Channel {
    pub const ALL: [Self; 3] = [Self::System, Self::Telegram, Self::Bark];

    fn enabled(self, n: &NotificationSettings) -> bool {
        match self {
            // 服务端版没有系统通知：开关忽略
            Self::System => n.system.enabled && cfg!(all(feature = "desktop", not(target_os = "android"))),
            Self::Telegram => n.telegram.enabled,
            Self::Bark => n.bark.enabled,
        }
    }

    /// 必填项都已填写；打开了开关但没填完的渠道跳过
    fn configured(self, n: &NotificationSettings) -> bool {
        self.missing(n).is_none()
    }

    /// 缺少的必填项说明
    fn missing(self, n: &NotificationSettings) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::Telegram if n.telegram.bot_token.is_empty() => Some("请填写 Telegram 机器人令牌"),
            Self::Telegram if n.telegram.chat_id.is_empty() => Some("请填写 Telegram Chat ID"),
            Self::Bark if n.bark.device_key.is_empty() => Some("请填写 Bark 设备密钥"),
            Self::Bark if n.bark.server_url.is_empty() => Some("请填写 Bark 服务器地址"),
            _ => None,
        }
    }
}

/// 设置页「测试」：用已保存的设置向指定渠道发一条测试消息（不看开关），失败时返回原因
pub async fn test(host: &Host, channel: Channel) -> AppResult<()> {
    let (n, lang) = {
        let s = host.settings.read().await;
        (s.notification.clone(), s.general.language)
    };
    if let Some(why) = channel.missing(&n) {
        return Err(AppError::validation(format!("notification.{}", field_name(channel)), why));
    }
    channels::send(host, &n, channel, &Event::Test.message(lang)).await
}

fn field_name(c: Channel) -> &'static str {
    match c {
        Channel::System => "system",
        Channel::Telegram => "telegram",
        Channel::Bark => "bark",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_follow_language() {
        let e = Event::LibraryAdded {
            anime: "葬送的芙莉莲".into(),
            episode: Some(3),
        };
        assert_eq!(e.message(Language::ZhCn).body, "葬送的芙莉莲 第 3 集");
        assert_eq!(e.message(Language::EnUs).title, "New episode ready");
        let m = Event::EpisodeMissing {
            anime: "X".into(),
            episodes: vec![4, 5],
        }
        .message(Language::ZhCn);
        assert!(m.body.contains("第 4, 5 集"), "{}", m.body);
        assert_eq!(Event::DiskLow { free_mb: 100 }.kind(), "diskLow");
    }

    #[test]
    fn events_respect_toggles() {
        let mut ev = NotificationEvents::default();
        let e = Event::DiskLow { free_mb: 1 };
        assert!(e.enabled(&ev));
        ev.disk_low = false;
        assert!(!e.enabled(&ev));
        assert!(Event::Test.enabled(&ev));
    }

    #[test]
    fn dedupe_failures_and_disk_cooldown() {
        let mut d = Dedupe::default();
        let now = Instant::now();
        let fail = Event::DownloadFailed {
            task_id: 7,
            anime: "A".into(),
            episode: None,
            reason: "x".into(),
        };
        assert!(d.admit(&fail, now));
        assert!(!d.admit(&fail, now), "同一任务只提醒一次");
        let disk = Event::DiskLow { free_mb: 1 };
        assert!(d.admit(&disk, now));
        assert!(!d.admit(&disk, now + Duration::from_secs(60)));
        assert!(d.admit(&disk, now + DISK_LOW_COOLDOWN + Duration::from_secs(1)));
        assert!(d.admit(&Event::Test, now));
    }

    #[cfg(feature = "server")]
    #[tokio::test]
    async fn update_notification_retries_a_failed_channel_without_resending_success() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let tmp = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(tmp.path()).await;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let bark = Arc::new(AtomicUsize::new(0));
        let telegram = Arc::new(AtomicUsize::new(0));
        let endpoints = axum::Router::new()
            .route(
                "/push",
                axum::routing::post({
                    let bark = bark.clone();
                    move || async move {
                        let code = if bark.fetch_add(1, Ordering::Relaxed) == 0 { 500 } else { 200 };
                        axum::Json(serde_json::json!({ "code": code }))
                    }
                }),
            )
            .route(
                "/botfixture/sendMessage",
                axum::routing::post({
                    let telegram = telegram.clone();
                    move || async move {
                        telegram.fetch_add(1, Ordering::Relaxed);
                        axum::Json(serde_json::json!({ "ok": true }))
                    }
                }),
            );
        let stub = tokio::spawn(async move { axum::serve(listener, endpoints).await.unwrap() });
        let event = Event::UpdateAvailable { version: "99.0.1".into() };

        deliver(&host, &event).await;
        assert!(!update_already_delivered(&host, Channel::Bark, "99.0.1").await);
        {
            let mut settings = host.settings.write().await;
            let notification = &mut settings.notification;
            notification.system.enabled = false;
            notification.bark.enabled = true;
            notification.bark.device_key = "fixture".into();
            notification.bark.server_url = format!("http://{addr}");
            notification.telegram.enabled = true;
            notification.telegram.bot_token = "fixture".into();
            notification.telegram.chat_id = "1".into();
            notification.telegram.api_url = format!("http://{addr}");
        }
        deliver(&host, &event).await;
        assert!(update_already_delivered(&host, Channel::Telegram, "99.0.1").await);
        assert!(!update_already_delivered(&host, Channel::Bark, "99.0.1").await);
        deliver(&host, &event).await;
        assert!(update_already_delivered(&host, Channel::Bark, "99.0.1").await);
        deliver(&host, &event).await;
        assert_eq!(telegram.load(Ordering::Relaxed), 1);
        assert_eq!(bark.load(Ordering::Relaxed), 2);
        stub.abort();
    }

    #[test]
    fn channels_need_required_fields() {
        let mut n = NotificationSettings::default();
        assert!(!Channel::Telegram.configured(&n));
        n.telegram.bot_token = "t".into();
        assert_eq!(Channel::Telegram.missing(&n), Some("请填写 Telegram Chat ID"));
        n.telegram.chat_id = "1".into();
        assert!(Channel::Telegram.configured(&n));
        assert!(!Channel::Telegram.enabled(&n), "默认关闭");
        assert!(Channel::Bark.missing(&n).is_some());
        assert_eq!(serde_json::to_value(Channel::Telegram).unwrap(), "telegram");
    }
}
