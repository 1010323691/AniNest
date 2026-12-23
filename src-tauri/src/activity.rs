//! Android 独立版哪些命令只能在应用活动时执行。
//! 单独成模块是为了能在本机跑测试，`android.rs` 只在 Android 目标下编译。

use std::future::Future;

use tokio::sync::watch;

use crate::core::{AppError, AppResult};

/// 命令执行期间必须一直满足的条件，不满足或中途变化即取消
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Need {
    /// 在前台、有网络，且不是计费网络（或用户已允许计费网络播放）
    Playback,
    /// 在前台、有网络。账号与同步请求每次只有几百字节到几十 KB，不受计费网络限制
    Online,
}

/// 受限命令及其条件；不在其中的命令由 `android.rs` 的白名单决定能否执行
pub fn need(cmd: &str) -> Option<Need> {
    match cmd {
        "create_stream" | "start_source_probe" | "get_danmaku" | "send_danmaku" => Some(Need::Playback),
        "cloud_login" | "cloud_send_code" | "cloud_register" | "cloud_reset_password" | "cloud_logout" | "cloud_sync_now" => Some(Need::Online),
        _ => None,
    }
}

/// 条件满足期间执行；不满足时不开始，中途变化即取消
pub async fn run<T>(met: &watch::Sender<bool>, work: impl Future<Output = AppResult<T>>) -> AppResult<T> {
    // 先订阅再检查：很快的停止又恢复也会让这次请求作废
    let mut changes = met.subscribe();
    if !*met.borrow() {
        return Err(AppError::Cancelled);
    }
    tokio::select! {
        biased;
        _ = changes.changed() => Err(AppError::Cancelled),
        result = work => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    const ACCOUNT: [&str; 6] = [
        "cloud_login",
        "cloud_send_code",
        "cloud_register",
        "cloud_reset_password",
        "cloud_logout",
        "cloud_sync_now",
    ];
    const PLAYBACK: [&str; 4] = ["create_stream", "start_source_probe", "get_danmaku", "send_danmaku"];

    /// 原生层上报的两个状态
    struct Device {
        online: watch::Sender<bool>,
        active: watch::Sender<bool>,
    }

    impl Device {
        fn new(online: bool, active: bool) -> Self {
            Self {
                online: watch::channel(online).0,
                active: watch::channel(active).0,
            }
        }

        fn signal(&self, cmd: &str) -> &watch::Sender<bool> {
            match need(cmd).expect(cmd) {
                Need::Playback => &self.active,
                Need::Online => &self.online,
            }
        }

        /// 命令能否执行；被拦下时请求不应发出
        async fn allows(&self, cmd: &str) -> bool {
            let sent = AtomicBool::new(false);
            let result = run(self.signal(cmd), async {
                sent.store(true, Ordering::Relaxed);
                Ok(())
            })
            .await;
            assert_eq!(result.is_ok(), sent.load(Ordering::Relaxed), "{cmd}");
            result.is_ok()
        }
    }

    #[tokio::test]
    async fn metered_network_limits_playback_but_not_account() {
        let device = Device::new(true, false);
        for cmd in ACCOUNT {
            assert!(device.allows(cmd).await, "{cmd} 不应被计费网络限制拦下");
        }
        for cmd in PLAYBACK {
            assert!(!device.allows(cmd).await, "{cmd} 在计费网络下仍应受限");
        }
    }

    #[tokio::test]
    async fn unmetered_allows_all_and_background_or_offline_blocks_all() {
        for (state, expected) in [(true, true), (false, false)] {
            let device = Device::new(state, state);
            for cmd in ACCOUNT.into_iter().chain(PLAYBACK) {
                assert_eq!(device.allows(cmd).await, expected, "{cmd}");
            }
        }
    }

    #[tokio::test]
    async fn leaving_cancels_running_commands() {
        for cmd in ACCOUNT.into_iter().chain(PLAYBACK) {
            let device = Device::new(true, true);
            let work = async {
                device.online.send_replace(false);
                device.active.send_replace(false);
                std::future::pending::<AppResult<()>>().await
            };
            assert!(matches!(run(device.signal(cmd), work).await, Err(AppError::Cancelled)), "{cmd}");
        }
    }

    #[tokio::test]
    async fn switching_to_metered_cancels_only_playback() {
        let device = Device::new(true, true);
        let work = async {
            device.active.send_replace(false);
            tokio::task::yield_now().await;
            Ok(())
        };
        assert!(run(device.signal("cloud_send_code"), work).await.is_ok());
        device.active.send_replace(true);
        let work = async {
            device.active.send_replace(false);
            std::future::pending::<AppResult<()>>().await
        };
        assert!(matches!(run(device.signal("create_stream"), work).await, Err(AppError::Cancelled)));
    }
}
