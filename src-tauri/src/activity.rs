//! Android 独立版的活动限制：界面在前台、有网络，且不是计费网络（或用户已允许）时才算「活动」。
//! 单独成模块是为了能在本机跑测试，`android.rs` 只在 Android 目标下编译。

use std::future::Future;

use tokio::sync::watch;

use crate::core::{AppError, AppResult};

/// 只有播放、测速和弹幕受活动限制：流量大，离开应用就该停。
/// 账号命令不在其中：每次只有几百字节，计费网络下也要能用；切去邮箱看验证码时也不该中断，
/// 否则服务端已经处理、客户端却当作取消。云服务请求自带 8 秒超时
pub fn required(cmd: &str) -> bool {
    matches!(cmd, "create_stream" | "start_source_probe" | "get_danmaku" | "send_danmaku")
}

/// 活动期间执行；不在活动状态时不开始，中途变化即取消
pub async fn run<T>(active: &watch::Sender<bool>, work: impl Future<Output = AppResult<T>>) -> AppResult<T> {
    // 先订阅再检查：很快的停止又恢复也会让这次请求作废
    let mut changes = active.subscribe();
    if !*active.borrow() {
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

    const ACCOUNT: [&str; 5] = ["cloud_login", "cloud_send_code", "cloud_register", "cloud_reset_password", "cloud_logout"];
    const RESTRICTED: [&str; 4] = ["create_stream", "start_source_probe", "get_danmaku", "send_danmaku"];

    /// 按 Android 入口的规则执行一条命令，返回结果与是否真的发出了请求
    async fn call(active: &watch::Sender<bool>, cmd: &str) -> (AppResult<()>, bool) {
        let sent = AtomicBool::new(false);
        let work = async {
            sent.store(true, Ordering::Relaxed);
            Ok(())
        };
        let result = if required(cmd) { run(active, work).await } else { work.await };
        (result, sent.load(Ordering::Relaxed))
    }

    #[tokio::test]
    async fn metered_network_limits_playback_but_not_account() {
        // 计费网络且未允许时，原生层上报的活动状态就是 false
        let active = watch::channel(false).0;
        for cmd in ACCOUNT {
            let (result, sent) = call(&active, cmd).await;
            assert!(result.is_ok() && sent, "{cmd} 不应被活动限制拦下：{result:?}");
        }
        for cmd in RESTRICTED {
            let (result, sent) = call(&active, cmd).await;
            assert!(matches!(result, Err(AppError::Cancelled)) && !sent, "{cmd} 在计费网络下仍应受限");
        }
    }

    #[tokio::test]
    async fn unmetered_network_allows_everything() {
        let active = watch::channel(true).0;
        for cmd in ACCOUNT.into_iter().chain(RESTRICTED) {
            let (result, sent) = call(&active, cmd).await;
            assert!(result.is_ok() && sent, "{cmd} 应能执行：{result:?}");
        }
    }

    #[tokio::test]
    async fn leaving_cancels_restricted_work() {
        let active = watch::channel(true).0;
        let work = async {
            active.send_replace(false);
            std::future::pending::<AppResult<()>>().await
        };
        assert!(matches!(run(&active, work).await, Err(AppError::Cancelled)));
        active.send_replace(true);
        assert!(run(&active, async { Ok(()) }).await.is_ok());
    }
}
