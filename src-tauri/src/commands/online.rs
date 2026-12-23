//! 在线追番：播放目录、逐集播放目标与剧集级观看进度

use serde::{Deserialize, Serialize};

use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::downloader::runner::EVENT_LIBRARY_CHANGED;
use crate::library::progress::{self, EpisodeKey};
use crate::online::candidates::{self, CandidateList};
use crate::online::catalog::{self, PlayCatalog};
use crate::online::stream::LeaseView;

/// 播放目录。`cache_first` 含义同 `get_anime`：先用本地资料，界面随后再请求一次最新的
pub async fn get_play_catalog(state: &Host, anime_id: i64, cache_first: Option<bool>) -> AppResult<PlayCatalog> {
    catalog::play_catalog(state, anime_id, cache_first.unwrap_or(false)).await
}

/// 正式文件终态不兼容时用户主动发起的「选择在线版本」：只对失败的这个文件、这一集有效
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fallback {
    pub media_id: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "kind")]
pub enum PlayTarget {
    /// 正式库里有可读文件：走原播放链路，不查资源站、不建 BT 任务
    Local { media_id: i64 },
    /// 没有可读的正式文件：本集的候选资源
    Candidates {
        #[serde(flatten)]
        list: CandidateList,
    },
    /// 资源库模式下没有本地文件：按原流程等自动下载（不做在线点播）
    LibraryOnly,
}

/// 接管预缓冲前只复核本集文件，不重新查询在线来源。
pub async fn local_episode_available(state: &Host, anime_id: i64, episode_key: String) -> AppResult<bool> {
    Ok(catalog::local_media(state, anime_id, &EpisodeKey::parse(&episode_key)?).await?.is_some())
}

/// 一集的播放目标：先由宿主新鲜检查正式文件，命中直接返回；否则（在线模式）查候选资源
pub async fn get_episode_target(state: &Host, anime_id: i64, episode_key: String, refresh: Option<bool>, fallback: Option<Fallback>) -> AppResult<PlayTarget> {
    let key = EpisodeKey::parse(&episode_key)?;
    let local = catalog::local_media(state, anime_id, &key).await?;
    match (&fallback, local) {
        (None, Some(media_id)) => return Ok(PlayTarget::Local { media_id }),
        (Some(f), _) => check_fallback(state, anime_id, &key, f).await?,
        (None, None) => {}
    }
    if state.settings.read().await.general.watch_mode != crate::config::WatchMode::Online {
        return Ok(PlayTarget::LibraryOnly);
    }
    let list = candidates::episode_candidates(state, anime_id, &key, refresh.unwrap_or(false)).await?;
    Ok(PlayTarget::Candidates { list })
}

/// 回退资格只对这一集的这个文件有效，不能拿去绕过其他集的本地短路
async fn check_fallback(state: &Host, anime_id: i64, key: &EpisodeKey, f: &Fallback) -> AppResult<()> {
    let file = crate::library::service::Library { db: &state.db }.file(f.media_id).await?;
    if file.anime_id != Some(anime_id) || file.episode != key.main_episode() {
        return Err(AppError::validation("fallback", "回退请求与当前剧集不符"));
    }
    Ok(())
}

pub async fn save_episode_progress(
    state: &Host,
    anime_id: i64,
    episode_key: String,
    position: f64,
    duration: Option<f64>,
    finished: bool,
    seq: i64,
) -> AppResult<bool> {
    let key = EpisodeKey::parse(&episode_key)?;
    if !position.is_finite() || duration.is_some_and(|d| !d.is_finite()) {
        return Err(AppError::validation("position", "播放位置无效"));
    }
    // 用宿主接收时间限制上界，设备时钟或异常序号不能阻塞后续写入。
    let seq = seq.min(progress::host_seq());
    let saved = progress::save(&state.db, anime_id, &key, position, duration, finished, seq).await?;
    if saved && finished {
        state.emit(EVENT_LIBRARY_CHANGED);
    }
    Ok(saved)
}

pub async fn set_episode_watched(state: &Host, anime_id: i64, episode_keys: Vec<String>, watched: bool) -> AppResult<()> {
    let keys = episode_keys.iter().map(|k| EpisodeKey::parse(k)).collect::<AppResult<Vec<_>>>()?;
    progress::set_watched(&state.db, anime_id, &keys, watched, progress::host_seq()).await?;
    state.emit(EVENT_LIBRARY_CHANGED);
    Ok(())
}

/// 在线租约的所有者：宿主会话范围 + 播放器实例 ID（同一会话的不同标签页互不影响）
fn stream_owner(client_id: &str) -> AppResult<String> {
    if client_id.is_empty() || client_id.len() > 64 || !client_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(AppError::validation("clientId", "播放器标识无效"));
    }
    Ok(format!("{}:{client_id}", crate::online::owner_scope()))
}

/// 选定候选后创建在线播放租约。宿主先复查正式文件：命中就返回本地目标，不建 BT 任务
#[allow(clippy::too_many_arguments)]
pub async fn create_stream(
    state: &Host,
    anime_id: i64,
    episode_key: String,
    candidate_id: String,
    client_id: String,
    idem_key: String,
    fallback: Option<Fallback>,
    probe_id: Option<String>,
) -> AppResult<StreamStart> {
    let key = EpisodeKey::parse(&episode_key)?;
    let owner = stream_owner(&client_id)?;
    if idem_key.is_empty() || idem_key.len() > 80 {
        return Err(AppError::validation("idemKey", "请求标识无效"));
    }
    match &fallback {
        Some(f) => check_fallback(state, anime_id, &key, f).await?,
        None => {
            if let Some(media_id) = catalog::local_media(state, anime_id, &key).await? {
                return Ok(StreamStart::Local { media_id });
            }
        }
    }
    if state.settings.read().await.general.watch_mode != crate::config::WatchMode::Online {
        return Err(AppError::conflict_t("onlineModeOnly", "只有在线追番模式可以在线播放"));
    }
    let epoch = state.gate.epoch();
    let release = candidates::resolve(state, anime_id, &key, &candidate_id).await?;
    let source = match state
        .online
        .probe_source(&owner, probe_id.as_deref(), anime_id, &key, &candidate_id, &release.torrent_url)
        .await
    {
        Some(source) => source,
        None => load_source(state, anime_id, &release).await?,
    };
    let _effects = state.gate.effects.read().await;
    if state.gate.epoch() != epoch || state.settings.read().await.general.watch_mode != crate::config::WatchMode::Online {
        return Err(AppError::conflict_t("onlineClosed", "在线播放暂不可用，请稍后再试"));
    }
    let lease = state
        .online
        .create(state, &owner, &idem_key, anime_id, &key, &release, source, probe_id.as_deref())
        .await?;
    // The selected lease now owns its files. Do not depend on the client receiving
    // this response to release the final probe reference.
    if let Some(id) = probe_id {
        state.online.cancel_probe(&owner, &id).await;
    }
    Ok(StreamStart::Stream { lease: Box::new(lease) })
}

/// 与下载器相同的规则：种子地址与用户配置的资源站或该番自定义 RSS 同主机时，才允许访问局域网地址
async fn trusted_torrent_host(state: &Host, anime_id: i64, torrent_url: &str) -> bool {
    let host = |u: &str| url::Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase));
    let Some(target) = host(torrent_url) else { return false };
    if state
        .settings
        .read()
        .await
        .subscription
        .sites
        .iter()
        .filter_map(|s| s.host())
        .any(|h| h == target)
    {
        return true;
    }
    let custom: Option<(Option<String>,)> = sqlx::query_as("SELECT custom_feed_url FROM subscription WHERE anime_id = ?")
        .bind(anime_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    custom.and_then(|(u,)| u).and_then(|u| host(&u)).as_deref() == Some(target.as_str())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "kind")]
pub enum StreamStart {
    Local { media_id: i64 },
    Stream { lease: Box<LeaseView> },
}

/// 状态查询兼心跳：前台播放期间每 15 秒调用一次续约
pub async fn stream_heartbeat(state: &Host, playback_id: String, client_id: String) -> AppResult<LeaseView> {
    state.online.heartbeat(&playback_id, &stream_owner(&client_id)?).await
}

pub async fn confirm_stream_file(state: &Host, playback_id: String, client_id: String, file_index: i32) -> AppResult<LeaseView> {
    state.online.confirm_file(&playback_id, &stream_owner(&client_id)?, file_index).await
}

pub async fn release_stream(state: &Host, playback_id: String, client_id: String) -> AppResult<()> {
    state.online.release(&playback_id, &stream_owner(&client_id)?).await
}

/// 桌面本地：在线播放交给 mpv（宿主确认的原子交接，见 `Player::play_stream`）
pub async fn play_stream_external(state: &Host, playback_id: String, client_id: String) -> AppResult<()> {
    state.player.play_stream(state, &playback_id, &stream_owner(&client_id)?).await
}

pub(crate) async fn load_source(
    state: &Host,
    anime_id: i64,
    release: &crate::subscription::service::FoundRelease,
) -> AppResult<crate::online::stream::StreamSourceOwned> {
    load_source_url(state, anime_id, &release.torrent_url).await
}

pub(crate) async fn load_source_url(state: &Host, anime_id: i64, url: &str) -> AppResult<crate::online::stream::StreamSourceOwned> {
    let source = if url.starts_with("magnet:") {
        crate::online::stream::StreamSourceOwned::Magnet(url.to_owned())
    } else {
        let allow_private = trusted_torrent_host(state, anime_id, url).await;
        let bytes = state.http.get_bytes(url, allow_private).await?;
        crate::downloader::engine::validate_torrent_bytes(&bytes)?;
        crate::online::stream::StreamSourceOwned::File(bytes)
    };
    Ok(source)
}

use crate::online::stream::probe::Snapshot;

pub async fn start_source_probe(
    state: &Host,
    anime_id: i64,
    episode_key: String,
    client_id: String,
    all: bool,
    request_id: String,
    allow_mkv: Option<bool>,
) -> AppResult<Snapshot> {
    let key = EpisodeKey::parse(&episode_key)?;
    let owner = stream_owner(&client_id)?;
    let settings = state.settings.read().await;
    if settings.general.watch_mode != crate::config::WatchMode::Online || (!all && !settings.general.auto_probe) {
        return Err(AppError::conflict_t("onlineClosed", "自动测速已关闭"));
    }
    drop(settings);
    state
        .online
        .start_probe(state, owner, request_id, anime_id, key, all, allow_mkv.unwrap_or(true))
        .await
}
pub async fn get_source_probe(state: &Host, client_id: String, probe_id: String) -> AppResult<Snapshot> {
    state.online.snapshot(&stream_owner(&client_id)?, &probe_id).await
}
pub async fn cancel_source_probe(state: &Host, client_id: String, probe_id: String) -> AppResult<()> {
    state.online.cancel_probe(&stream_owner(&client_id)?, &probe_id).await;
    Ok(())
}
pub async fn report_stream_quality(state: &Host, client_id: String, playback_id: String, waits: u32, wait_ms: u64, played_ms: u64) -> AppResult<()> {
    state
        .online
        .quality(state, &stream_owner(&client_id)?, &playback_id, waits, wait_ms, played_ms)
        .await
}
