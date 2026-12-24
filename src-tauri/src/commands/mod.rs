//! 界面可调用的全部命令。桌面版经 Tauri IPC、服务端版经 HTTP 调用同一个 [`dispatch`]。

pub mod app;
pub mod cloud;
pub mod danmaku;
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
        "get_banners" => discovery::get_banners, anime: Vec<discovery::BannerTarget>;
        "get_list_progress" => discovery::get_list_progress, key: String;
        "get_source_status" => discovery::get_source_status;
        "probe_source" => discovery::probe_source;
        "search_anime" => discovery::search_anime, keyword: String, offset: Option<i64>;
        "get_anime" => discovery::get_anime, id: i64, cache_first: Option<bool>;
        "get_anime_fetch_status" => discovery::get_anime_fetch_status, id: i64;
        "retry_anime_fetch" => discovery::retry_anime_fetch, id: i64;
        "list_subscriptions" => subscription::list_subscriptions;
        "subscribe" => subscription::subscribe, anime_id: i64, range: Option<crate::subscription::service::EpisodeRange>;
        "unsubscribe" => subscription::unsubscribe, id: i64, expected_mode: Option<crate::config::WatchMode>, delete_library: Option<bool>;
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
        "get_play_catalog" => online::get_play_catalog, anime_id: i64, cache_first: Option<bool>;
        "local_episode_available" => online::local_episode_available, anime_id: i64, episode_key: String;
        "get_episode_target" => online::get_episode_target, anime_id: i64, episode_key: String, refresh: Option<bool>, fallback: Option<online::Fallback>;
        "save_episode_progress" => online::save_episode_progress, anime_id: i64, episode_key: String, position: f64, duration: Option<f64>, finished: bool, seq: i64;
        "set_episode_watched" => online::set_episode_watched, anime_id: i64, episode_keys: Vec<String>, watched: bool;
        "start_source_probe" => online::start_source_probe, anime_id:i64, episode_key:String, client_id:String, all:bool, request_id:String, allow_mkv:Option<bool>;
        "get_source_probe" => online::get_source_probe, client_id:String, probe_id:String;
        "cancel_source_probe" => online::cancel_source_probe, client_id:String, probe_id:String;
        "report_stream_quality" => online::report_stream_quality, client_id:String, playback_id:String, waits:u32, wait_ms:u64, played_ms:u64;
        "create_stream" => online::create_stream, anime_id: i64, episode_key: String, candidate_id: String, client_id: String, idem_key: String, fallback: Option<online::Fallback>, probe_id: Option<String>;
        "stream_heartbeat" => online::stream_heartbeat, playback_id: String, client_id: String;
        "confirm_stream_file" => online::confirm_stream_file, playback_id: String, client_id: String, file_index: i32;
        "release_stream" => online::release_stream, playback_id: String, client_id: String;
        "play_stream_external" => online::play_stream_external, playback_id: String, client_id: String;
        "get_danmaku" => danmaku::get_danmaku, anime_id: i64, episode_key: String;
        "send_danmaku" => danmaku::send_danmaku, anime_id: i64, episode_key: String, time: f64, mode: u8, color: u32, text: String;
        "cloud_status" => cloud::cloud_status;
        "finish_login_guide" => cloud::finish_login_guide;
        "cloud_send_code" => cloud::cloud_send_code, email: String, purpose: crate::cloud::CodePurpose;
        "cloud_register" => cloud::cloud_register, email: String, password: String, display_name: String, code: String;
        "cloud_reset_password" => cloud::cloud_reset_password, email: String, code: String, password: String;
        "cloud_login" => cloud::cloud_login, email: String, password: String;
        "cloud_logout" => cloud::cloud_logout;
        "cloud_sync_status" => cloud::cloud_sync_status;
        "cloud_sync_now" => cloud::cloud_sync_now;
        "set_cloud_sync" => cloud::set_cloud_sync, enabled: bool;
        "cloud_sync_adopt" => cloud::cloud_sync_adopt;
        "get_held_downloads" => subscription::get_held_downloads;
        "start_held_downloads" => subscription::start_held_downloads, ids: Vec<i64>, unwatched_only: bool;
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

#[cfg(test)]
mod online_regression {
    use super::*;
    use serde_json::json;
    #[tokio::test]
    async fn local_ipc() {
        let tmp = tempfile::tempdir().unwrap();
        let h = subscription::tests::host(tmp.path()).await;
        let f = tmp.path().join("a.mp4");
        std::fs::write(&f, b"x").unwrap();
        sqlx::raw_sql("INSERT INTO anime(id,name,name_cn) VALUES (1,'A','A')")
            .execute(&h.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO media_file (id,anime_id,title,episode,path,size,source) VALUES(77,1,'A',1,?,1,'import')")
            .bind(f.to_str())
            .execute(&h.db)
            .await
            .unwrap();
        let args = json!({"animeId":1,"episodeKey":"ep:1","candidateId":"a","clientId":"c","idemKey":"b"});
        let target = dispatch(&h, "get_episode_target", args.clone()).await.unwrap();
        assert_eq!(dispatch(&h, "local_episode_available", args.clone()).await.unwrap(), true);
        let stream = dispatch(&h, "create_stream", args.clone()).await.unwrap();
        assert_eq!(stream["mediaId"], 77);
        assert_eq!(target["mediaId"], 77);
        std::fs::write(&f, b"").unwrap();
        assert_eq!(dispatch(&h, "local_episode_available", args).await.unwrap(), false);
        let key = EpisodeKey::main(1);
        let target = || crate::online::catalog::local_media(&h, 1, &key);
        assert_eq!(target().await.unwrap(), None);
        std::fs::write(&f, b"x").unwrap();
        assert_eq!(target().await.unwrap(), Some(77));
    }
    #[tokio::test]
    async fn backup_unfollowed() {
        let tmp = tempfile::tempdir().unwrap();
        let h = subscription::tests::host(tmp.path()).await;
        sqlx::raw_sql(
            "INSERT INTO anime(id,name,name_cn) VALUES (1,'A','A');INSERT INTO episode_progress(anime_id,episode_key,position) VALUES (1,'ep:1',164);",
        )
        .execute(&h.db)
        .await
        .unwrap();
        let backup = data::export_data(&h).await.unwrap();
        let t = tempfile::tempdir().unwrap();
        let other = subscription::tests::host(t.path()).await;
        let report = data::import_data(&other, serde_json::to_value(backup).unwrap()).await.unwrap();
        assert_eq!(report.episodes_restored, 1);
    }
    #[tokio::test]
    async fn range_confirmation_and_unfollow_check_host_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let h = subscription::tests::host(tmp.path()).await;
        sqlx::raw_sql(
            "INSERT INTO anime(id,name,name_cn,eps) VALUES(1,'A','A',100);
                       INSERT INTO subscription(id,anime_id,keyword,range_confirmed) VALUES(1,1,'A',0);",
        )
        .execute(&h.db)
        .await
        .unwrap();
        let sub = dispatch(&h, "update_subscription", json!({"id":1,"patch":{"confirmRange":true}}))
            .await
            .unwrap();
        assert_eq!(sub["rangeConfirmed"], true);
        assert!(dispatch(&h, "unsubscribe", json!({"id":1,"expectedMode":"online"})).await.is_err());
        assert_eq!(dispatch(&h, "list_subscriptions", json!({})).await.unwrap()[0]["rangeConfirmed"], true);
        settings::update_settings(&h, json!({"general":{"watchMode":"online"}})).await.unwrap();
        dispatch(&h, "unsubscribe", json!({"id":1,"expectedMode":"online"})).await.unwrap();
    }

    #[tokio::test]
    async fn stale_gate() {
        let tmp = tempfile::tempdir().unwrap();
        let h = subscription::tests::host(tmp.path()).await;
        let s = h.settings.read().await.clone();
        assert!(h.gate.open());
        settings::update_settings(&h, json!({"general":{"watchMode":"online"}})).await.unwrap();
        assert!(!h.gate.open());
        crate::downloader::runner::refresh_gate(&h, &s).await;

        assert!(!h.gate.open());
    }
    use crate::library::{
        progress::{self, EpisodeKey},
        service::Library,
    };
    #[tokio::test]
    async fn existing_media_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let h = subscription::tests::host(tmp.path()).await;
        let t = tempfile::tempdir().unwrap();
        let other = subscription::tests::host(t.path()).await;
        sqlx::raw_sql("INSERT INTO anime(id,name,name_cn) VALUES (1,'A','A');INSERT INTO subscription(anime_id,keyword) VALUES(1,'A');INSERT INTO episode_progress(anime_id,episode_key,position) VALUES (1,'ep:1',164);").execute(&h.db).await.unwrap();
        let backup = data::export_data(&h).await.unwrap();
        sqlx::raw_sql("INSERT INTO anime(id,name,name_cn) VALUES (1,'A','A');INSERT INTO media_file (id,anime_id,title,episode,path,size,source) VALUES(77,1,'A',1,'local.mp4',1,'import')").execute(&other.db).await.unwrap();
        let report = data::import_data(&other, serde_json::to_value(backup).unwrap()).await.unwrap();
        let file = Library { db: &other.db }.file(77).await.unwrap();
        assert_eq!(report.episodes_restored, 1);
        assert_eq!(file.position, Some(164.0));
    }
    #[tokio::test]
    async fn host_clock_orders_web_and_local_progress() {
        let tmp = tempfile::tempdir().unwrap();
        let h = subscription::tests::host(tmp.path()).await;
        sqlx::raw_sql(
            "INSERT INTO anime(id,name,name_cn) VALUES (1,'A','A');
            INSERT INTO media_file (id,anime_id,title,episode,path,size,source) VALUES(77,1,'A',1,'local.mp4',1,'import')",
        )
        .execute(&h.db)
        .await
        .unwrap();
        let k = EpisodeKey::main(1);
        let old_phone = chrono::Utc::now().timestamp_millis() + 60_000;
        progress::save(&h.db, 1, &k, 30., Some(100.), false, old_phone).await.unwrap();
        let stale = progress::host_seq();
        library::set_watched(&h, vec![77], false, Some(true)).await.unwrap();
        let save = |seq, position| {
            dispatch(
                &h,
                "save_episode_progress",
                json!({
                    "animeId":1, "episodeKey":"ep:1", "position":position, "duration":100, "finished":false, "seq":seq
                }),
            )
        };
        assert_eq!(save(stale, 70).await.unwrap(), false);
        assert_eq!(save(progress::host_seq(), 42).await.unwrap(), true);
        assert_eq!(save(stale, 80).await.unwrap(), false);
        dispatch(
            &h,
            "set_episode_watched",
            json!({"animeId":1, "episodeKeys":["ep:1"], "watched":false, "seq":i64::MAX}),
        )
        .await
        .unwrap();
        assert_eq!(save(progress::host_seq(), 16).await.unwrap(), true);
        assert_eq!(progress::of_anime(&h.db, 1).await.unwrap()["ep:1"].position, 16.);
    }

    #[tokio::test]
    async fn local_reset() {
        let tmp = tempfile::tempdir().unwrap();
        let h = subscription::tests::host(tmp.path()).await;
        sqlx::raw_sql("INSERT INTO anime(id,name,name_cn) VALUES (1,'A','A');INSERT INTO media_file (id,anime_id,title,episode,path,size,source) VALUES(77,1,'A',1,'local.mp4',1,'import')").execute(&h.db).await.unwrap();
        let k = EpisodeKey::main(1);
        progress::save(&h.db, 1, &k, 30., Some(100.), false, 100).await.unwrap();
        library::set_watched(&h, vec![77], false, Some(true)).await.unwrap();
        let saved = progress::save(&h.db, 1, &k, 100., Some(100.), true, 101).await.unwrap();

        assert!(!saved);
        sqlx::query("INSERT INTO subscription(anime_id,keyword) VALUES(1,'A')")
            .execute(&h.db)
            .await
            .unwrap();
        let subs = dispatch(&h, "list_subscriptions", json!({})).await.unwrap();
        assert!(subs[0]["lastWatchedAt"].is_null());
        let lib = Library { db: &h.db };
        lib.register(Some(1), "A", Some(1), &tmp.path().join("another.mp4"), 1, "scan", None)
            .await
            .unwrap();
        let resets: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM playback_history WHERE reset=1")
            .fetch_one(&h.db)
            .await
            .unwrap();
        assert_eq!(resets, 2);
    }
}
