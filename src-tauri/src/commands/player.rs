use crate::core::AppResult;
use crate::core::host::Host;
use crate::player::session::PlayerState;

pub async fn play_media(state: &Host, id: i64) -> AppResult<()> {
    state.player.play(state, id).await
}

pub async fn stop_player(state: &Host) -> AppResult<()> {
    state.player.stop().await;
    Ok(())
}

pub async fn get_player_state(state: &Host) -> AppResult<PlayerState> {
    Ok(state.player.state(state).await)
}
