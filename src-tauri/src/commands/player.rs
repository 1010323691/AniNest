use crate::core::AppResult;
use crate::core::host::Host;
use crate::player::session::PlayerState;
use crate::providers::aniskip::SkipTimes;

pub async fn play_media(state: &Host, id: i64) -> AppResult<()> {
    state.player.play(state, id).await
}

pub async fn stop_player(state: &Host) -> AppResult<()> {
    state.player.stop().await;
    Ok(())
}

/// 一个媒体库文件的片头片尾区间；`duration` 是播放器读到的实际时长（秒）
pub async fn get_skip_times(state: &Host, id: i64, duration: f64) -> AppResult<SkipTimes> {
    crate::player::skip::skip_times(state, id, duration).await
}

/// 播放页的字幕轨道（外挂字幕 + 内封文字字幕）
pub async fn list_subtitles(state: &Host, id: i64) -> AppResult<Vec<crate::web_subtitles::Track>> {
    crate::media_http::list_subtitles(state, id).await
}

/// 播放页：主音轨的编码，以及服务器能否把它转成 AAC
pub async fn media_audio(state: &Host, id: i64) -> AppResult<crate::media_http::AudioInfo> {
    crate::media_http::audio_info(state, id).await
}

/// 播放页 ASS 字幕要用的字体
pub async fn subtitle_fonts(state: &Host, id: i64) -> AppResult<crate::web_subtitles::SubtitleFonts> {
    crate::media_http::subtitle_fonts(state, id).await
}

/// 播放页读取媒体与字幕的地址前缀：桌面版是本机媒体服务，服务端版为空（用网页自身的地址）
pub async fn get_media_base(_state: &Host) -> AppResult<Option<&'static str>> {
    Ok(crate::media_http::local_base())
}

pub async fn get_player_state(state: &Host) -> AppResult<PlayerState> {
    Ok(state.player.state(state).await)
}

/// 画质增强：插帧运行环境的状态（设置页轮询 / 收到 enhance-changed 时刷新）
pub async fn get_enhance_status(state: &Host) -> AppResult<crate::player::enhance::RuntimeStatus> {
    Ok(state.player.runtime.status(&state.paths.root))
}

/// 后台下载并安装插帧运行环境，进度通过 enhance-changed 事件通知
pub async fn install_enhance_runtime(state: &Host) -> AppResult<crate::player::enhance::RuntimeStatus> {
    state.player.runtime.install(state)?;
    Ok(state.player.runtime.status(&state.paths.root))
}

/// 删除插帧运行环境。正在播放时先关闭播放器（它加载着运行环境里的 DLL，Windows 上删不掉）
pub async fn remove_enhance_runtime(state: &Host) -> AppResult<crate::player::enhance::RuntimeStatus> {
    if state.player.runtime.is_installing() {
        return Err(crate::core::AppError::Conflict("插帧组件正在安装，请稍后再试".into()));
    }
    state.player.stop().await;
    state.player.runtime.remove(&state.paths.root)?;
    state.emit(crate::player::enhance::EVENT_ENHANCE_CHANGED);
    Ok(state.player.runtime.status(&state.paths.root))
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use std::time::{Duration, Instant};

    use crate::player::enhance::{RUNTIME_ZIP_ENV, RuntimeStatus, runtime_dir};

    /// 用本地打好的插帧组件 zip 走一遍安装、预热与删除（scripts/build-vfi-runtime.ps1 或 build-vfi-runtime-macos.sh 的产物）：
    /// `ANINEST_VFI_RUNTIME_ZIP=<zip> cargo test --lib installs_enhance_runtime -- --ignored`
    #[tokio::test]
    #[ignore = "需要本地插帧组件 zip"]
    async fn installs_enhance_runtime_from_local_zip() {
        if std::env::var_os(RUNTIME_ZIP_ENV).is_none() {
            eprintln!("未设置 {RUNTIME_ZIP_ENV}，跳过");
            return;
        }
        let tmp = tempfile::tempdir().expect("tmp");
        let host = super::super::subscription::tests::host(tmp.path()).await;
        assert!(matches!(super::get_enhance_status(&host).await.expect("status"), RuntimeStatus::Missing { .. }));
        super::install_enhance_runtime(&host).await.expect("install");
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            match super::get_enhance_status(&host).await.expect("status") {
                RuntimeStatus::Ready { .. } => break,
                RuntimeStatus::Installing { .. } if Instant::now() < deadline => tokio::time::sleep(Duration::from_millis(200)).await,
                other => panic!("安装没有完成：{other:?}"),
            }
        }
        let dir = runtime_dir(&host.paths.root);
        #[cfg(windows)]
        {
            assert!(dir.join("python.exe").is_file() && dir.join("vs-plugins/librife.dll").is_file());
            assert!(dir.join("Lib/site-packages/vapoursynth/vsscript.dll").is_file());
        }
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::fs::PermissionsExt;
            let mpv = crate::player::enhance::bundled_mpv(&host.paths.root).expect("组件里的 mpv");
            assert!(std::fs::metadata(&mpv).expect("mpv").permissions().mode() & 0o111 != 0, "mpv 保留可执行位");
            assert!(dir.join("vs-plugins/librifeml.dylib").is_file() && dir.join("vs-plugins/models/rife-v4.6.mlmodelc").is_dir());
        }
        assert!(matches!(
            super::remove_enhance_runtime(&host).await.expect("remove"),
            RuntimeStatus::Missing { .. }
        ));
        assert!(!dir.exists());
    }
}
