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

pub async fn get_player_state(state: &Host) -> AppResult<PlayerState> {
    Ok(state.player.state(state).await)
}
