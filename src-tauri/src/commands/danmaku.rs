//! 弹幕：播放页按番剧与剧集键取弹幕，用户发的弹幕只存本地（ADR 0011）

use crate::core::AppResult;
use crate::core::host::Host;
use crate::danmaku::{self, Comment, Danmaku};
use crate::library::progress::EpisodeKey;

pub async fn get_danmaku(state: &Host, anime_id: i64, episode_key: String) -> AppResult<Danmaku> {
    danmaku::get(state, anime_id, &EpisodeKey::parse(&episode_key)?).await
}

pub async fn send_danmaku(state: &Host, anime_id: i64, episode_key: String, time: f64, mode: u8, color: u32, text: String) -> AppResult<Comment> {
    let key = EpisodeKey::parse(&episode_key)?;
    danmaku::send(state, anime_id, &key, danmaku::normalize(time, mode, color, &text)?).await
}
