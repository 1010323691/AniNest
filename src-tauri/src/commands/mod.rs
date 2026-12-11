//! 界面可调用的全部命令。桌面版经 Tauri IPC、服务端版经 HTTP 调用同一个 [`dispatch`]。

pub mod app;
pub mod data;
pub mod discovery;
pub mod downloads;
pub mod library;
pub mod online;
pub mod player;
pub mod settings;
pub mod subscription;

use serde_json::Value;

use crate::core::host::Host;
use crate::core::{AppError, AppResult};

/// 按命令名分发：参数是界面传来的 camelCase 对象，返回值序列化为 JSON
macro_rules! routes {
    ($host:ident, $cmd:ident, $args:ident; $( $name:literal => $f:path $(, $p:ident : $t:ty)* ; )*) => {
        match $cmd {
            $(
                $name => {
                    #[derive(serde::Deserialize)]
                    #[serde(rename_all = "camelCase")]
                    #[allow(dead_code)]
                    struct Args { $( $p: $t, )* }
                    #[allow(unused_variables)]
                    let Args { $( $p, )* } = serde_json::from_value::<Args>($args)?;
                    Ok(serde_json::to_value($f($host $(, $p)*).await?)?)
                }
            )*
            _ => Err(AppError::NotFound),
        }
    };
}

pub async fn dispatch(host: &Host, cmd: &str, args: Value) -> AppResult<Value> {
    // 界面开着就会不断调用命令：据此判断有没有人在用，没人用时后台不预加载番剧列表
    host.ui_active_at.store(chrono::Utc::now().timestamp(), std::sync::atomic::Ordering::Relaxed);
    let args = if args.is_null() { Value::Object(Default::default()) } else { args };
    routes! { host, cmd, args;
        "get_app_info" => app::get_app_info;
        "get_release_notes" => app::get_release_notes, since: Option<String>;
        "list_dirs" => app::list_dirs, path: Option<std::path::PathBuf>;
        "get_settings" => settings::get_settings;
        "get_watch_status" => settings::get_watch_status;
        "export_data" => data::export_data;
        "import_data" => data::import_data, data: Value;
        "get_diagnostics" => data::get_diagnostics;
        "test_network" => data::test_network;
        "complete_onboarding" => data::complete_onboarding;
        "update_settings" => settings::update_settings, patch: Value;
        "reset_settings" => settings::reset_settings;
        "detect_site" => settings::detect_site, input: String;
        "test_notification" => settings::test_notification, channel: crate::notify::Channel;
        "get_calendar" => discovery::get_calendar, refresh: Option<bool>, force: Option<bool>;
        "get_season" => discovery::get_season, year: u16, season: u8, refresh: Option<bool>, force: Option<bool>;
        "get_list_progress" => discovery::get_list_progress, key: String;
        "get_source_status" => discovery::get_source_status;
        "probe_source" => discovery::probe_source;
        "search_anime" => discovery::search_anime, keyword: String, offset: Option<i64>;
        "get_anime" => discovery::get_anime, id: i64;
        "list_subscriptions" => subscription::list_subscriptions;
        "subscribe" => subscription::subscribe, anime_id: i64, range: Option<crate::subscription::service::EpisodeRange>;
        "unsubscribe" => subscription::unsubscribe, id: i64;
        "prepare_subscribe" => subscription::prepare_subscribe, anime_id: i64;
        "draft_status" => subscription::draft_status, draft_id: i64;
        "confirm_subscribe" => subscription::confirm_subscribe, draft_id: i64, group: Option<String>, version: Option<String>, range: Option<crate::subscription::service::EpisodeRange>;
        "cancel_subscribe" => subscription::cancel_subscribe, draft_id: i64;
        "downgrade_offer" => subscription::downgrade_offer, id: i64;
        "accept_downgrade" => subscription::accept_downgrade, id: i64, tiers: Vec<String>;
        "switch_group" => subscription::switch_group, id: i64, group: Option<String>, version: Option<String>;
        "export_subscriptions" => subscription::export_subscriptions;
        "import_subscriptions" => subscription::import_subscriptions, data: Value;
        "update_subscription" => subscription::update_subscription, id: i64, patch: crate::subscription::service::SubscriptionPatch;
        "choose_release" => subscription::choose_release, release_id: i64, episode: Option<i64>;
        "list_release_groups" => subscription::list_release_groups, subscription_id: i64;
        "list_releases" => subscription::list_releases, subscription_id: i64;
        "refresh_subscription" => subscription::refresh_subscription, id: i64;
        "refresh_all_subscriptions" => subscription::refresh_all_subscriptions;
        "get_downloads" => downloads::get_downloads;
        "pause_download" => downloads::pause_download, id: i64;
        "resume_download" => downloads::resume_download, id: i64;
        "retry_download" => downloads::retry_download, id: i64;
        "keep_download_source" => downloads::keep_download_source, id: i64;
        "reset_download_episode" => downloads::reset_download_episode, id: i64;
        "remove_download" => downloads::remove_download, id: i64, delete_files: bool;
        "list_library" => library::list_library;
        "list_library_files" => library::list_library_files, anime_id: Option<i64>, title: String;
        "scan_library" => library::scan_library;
        "import_folder" => library::import_folder, path: std::path::PathBuf;
        "delete_media_file" => library::delete_media_file, id: i64, resume_only: Option<bool>;
        "save_playback" => library::save_playback, id: i64, position: f64, duration: Option<f64>, finished: bool;
        "set_watched" => library::set_watched, ids: Vec<i64>, watched: bool, all_versions: Option<bool>;
        "adjacent_media" => library::adjacent_media, id: i64, forward: bool;
        "match_library_title" => library::match_library_title, title: String, anime_id: i64;
        "get_play_catalog" => online::get_play_catalog, anime_id: i64;
        "get_episode_target" => online::get_episode_target, anime_id: i64, episode_key: String, refresh: Option<bool>, fallback: Option<online::Fallback>;
        "save_episode_progress" => online::save_episode_progress, anime_id: i64, episode_key: String, position: f64, duration: Option<f64>, finished: bool, seq: i64;
        "set_episode_watched" => online::set_episode_watched, anime_id: i64, episode_keys: Vec<String>, watched: bool, seq: i64;
        "create_stream" => online::create_stream, anime_id: i64, episode_key: String, candidate_id: String, client_id: String, idem_key: String, fallback: Option<online::Fallback>;
        "stream_heartbeat" => online::stream_heartbeat, playback_id: String, client_id: String;
        "confirm_stream_file" => online::confirm_stream_file, playback_id: String, client_id: String, file_index: i32;
        "release_stream" => online::release_stream, playback_id: String, client_id: String;
        "play_stream_external" => online::play_stream_external, playback_id: String, client_id: String;
        "play_media" => player::play_media, id: i64;
        "stop_player" => player::stop_player;
        "get_player_state" => player::get_player_state;
        "get_skip_times" => player::get_skip_times, id: i64, duration: f64;
        "list_subtitles" => player::list_subtitles, id: i64;
        "subtitle_fonts" => player::subtitle_fonts, id: i64;
        "media_audio" => player::media_audio, id: i64;
        "get_media_base" => player::get_media_base;
        "get_enhance_status" => player::get_enhance_status;
        "install_enhance_runtime" => player::install_enhance_runtime;
        "remove_enhance_runtime" => player::remove_enhance_runtime;
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn any_command_marks_the_ui_active() {
        let tmp = tempfile::tempdir().expect("tmp");
        let host = super::subscription::tests::host(tmp.path()).await;
        assert!(crate::scheduler::ui_idle(&host), "从没有界面调用过：视为没人在用");
        super::dispatch(&host, "get_source_status", serde_json::Value::Null).await.expect("dispatch");
        assert!(!crate::scheduler::ui_idle(&host), "界面调用过命令后恢复预加载");
    }
}
