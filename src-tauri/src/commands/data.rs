//! 数据导出 / 导入（设置、订阅、观看进度，桌面版与 NAS 版之间迁移）、诊断信息、首次引导与网络检测。

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{Settings, secret};
use crate::core::host::Host;
use crate::core::{AppError, AppResult};
use crate::scheduler::EVENT_SUBSCRIPTIONS_CHANGED;

pub const EXPORT_FORMAT: &str = "aninest-export";
/// 2：增加剧集级观看进度（`episodes`，在线与本地播放共用）；读取 1 版时该项为空
/// 3：增加用户自己发的弹幕（`danmaku`）；读取更早的版本时该项为空
pub const EXPORT_VERSION: u32 = 3;
/// 导入时从导出文件里取用的设置分区；存储目录随机器而定、代理含密码，都保留本机的
const IMPORT_SECTIONS: [&str; 5] = ["general", "download", "subscription", "player", "network"];
/// 分区里随宿主而定、不随备份迁移的字段：业务模式由目标宿主自己决定
const LOCAL_ONLY: [(&str, &str); 2] = [("network", "proxyUrl"), ("general", "watchMode")];
const ONBOARDING_KEY: &str = "onboarding.done";

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AnimeRow {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub name_cn: String,
    pub cover: Option<String>,
    pub air_date: Option<String>,
    pub air_weekday: Option<i64>,
    pub eps: Option<i64>,
    pub score: Option<f64>,
    pub platform: Option<String>,
    #[serde(default)]
    pub aliases: String,
}

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionRow {
    pub anime_id: i64,
    pub status: String,
    pub custom_feed_url: Option<String>,
    pub keyword: String,
    pub group_name: Option<String>,
    pub resolution: Option<String>,
    pub subtitle: Option<String>,
    #[serde(default)]
    pub include_words: String,
    #[serde(default)]
    pub exclude_words: String,
    pub episode_offset: Option<i64>,
    pub start_episode: Option<i64>,
    #[serde(default)]
    pub skipped_episodes: String,
    #[serde(default)]
    pub include_any: bool,
    pub archived_at: Option<String>,
    /// 指定的版本（与 group_name 一起生效）
    #[serde(default)]
    pub pinned_version: Option<String>,
    /// 接受的降级档位（逗号分隔）
    #[serde(default)]
    pub accepted_downgrade: String,
    /// 下载范围是否已确认（在线模式新增的长番可能待确认）；旧备份没有这个字段，视为已确认
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub range_confirmed: Option<bool>,
}

/// 观看进度按（番剧，集数）记录：两台机器上的文件路径不同
#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackRow {
    pub anime_id: i64,
    pub episode: i64,
    pub position: f64,
    pub duration: Option<f64>,
    pub finished: bool,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marked_at: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reset: bool,
}

/// 剧集级观看进度：按（番剧，规范剧集键）记录，在线播放的进度也在这里
#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeProgressRow {
    pub anime_id: i64,
    pub episode_key: String,
    pub bgm_episode_id: Option<i64>,
    pub position: f64,
    pub duration: Option<f64>,
    pub finished: bool,
    pub seq: i64,
    pub updated_at: String,
}

/// 用户自己发的弹幕（只存本地，随备份迁移）
#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DanmakuRow {
    pub anime_id: i64,
    pub episode_key: String,
    pub time: f64,
    pub mode: i64,
    pub color: i64,
    pub text: String,
    pub created_at: i64,
}

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SeriesRow {
    pub anime_id: i64,
    pub root_id: i64,
    pub root_name: Option<String>,
    pub root_name_cn: Option<String>,
    pub root_air_date: Option<String>,
    pub season: u32,
    pub episode_offset: u32,
    pub version: u32,
    pub film_title: Option<String>,
}

const BACKED_UP_ANIME: &str = "SELECT anime_id FROM subscription WHERE draft = 0
    UNION SELECT anime_id FROM media_file WHERE anime_id IS NOT NULL
    UNION SELECT anime_id FROM pending_playback
    UNION SELECT anime_id FROM episode_progress
    UNION SELECT anime_id FROM danmaku_local";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportData {
    pub format: String,
    pub version: u32,
    pub app_version: String,
    pub exported_at: String,
    pub settings: Value,
    pub anime: Vec<AnimeRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub series: Vec<SeriesRow>,
    pub subscriptions: Vec<SubscriptionRow>,
    pub playback: Vec<PlaybackRow>,
    #[serde(default)]
    pub episodes: Vec<EpisodeProgressRow>,
    #[serde(default)]
    pub danmaku: Vec<DanmakuRow>,
}

#[derive(Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub settings: bool,
    pub subscriptions_added: u64,
    pub subscriptions_skipped: u64,
    pub playback_restored: u64,
    pub episodes_restored: u64,
    pub danmaku_restored: u64,
}

fn export_settings(s: &Settings) -> Value {
    let mut v = serde_json::to_value(secret::redacted(s)).unwrap_or(Value::Null);
    if let Some(obj) = v.as_object_mut() {
        obj.retain(|k, _| IMPORT_SECTIONS.contains(&k.as_str()));
        for (section, key) in LOCAL_ONLY {
            if let Some(sec) = obj.get_mut(section).and_then(Value::as_object_mut) {
                sec.remove(key);
            }
        }
    }
    v
}

pub async fn export_data(state: &Host) -> AppResult<ExportData> {
    let settings = export_settings(&*state.settings.read().await);
    let anime = sqlx::query_as::<_, AnimeRow>(sqlx::AssertSqlSafe(format!(
        "SELECT a.id, a.name, a.name_cn, a.cover, a.air_date, a.air_weekday, a.eps, a.score, a.platform, a.aliases
         FROM anime a WHERE a.id IN ({BACKED_UP_ANIME})
            OR a.id IN (SELECT root_id FROM anime_series WHERE anime_id IN ({BACKED_UP_ANIME}))
         ORDER BY a.id",
    )))
    .fetch_all(&state.db)
    .await?;
    let series = sqlx::query_as::<_, SeriesRow>(sqlx::AssertSqlSafe(format!(
        "SELECT anime_id, root_id, root_name, root_name_cn, root_air_date, season, episode_offset, version, film_title
         FROM anime_series WHERE anime_id IN ({BACKED_UP_ANIME})
            OR anime_id IN (SELECT root_id FROM anime_series WHERE anime_id IN ({BACKED_UP_ANIME}))
         ORDER BY anime_id",
    )))
    .fetch_all(&state.db)
    .await?;
    let subscriptions = sqlx::query_as::<_, SubscriptionRow>(
        "SELECT anime_id, status, custom_feed_url, keyword, group_name, resolution, subtitle, include_words, exclude_words, episode_offset, start_episode, skipped_episodes, include_any, archived_at, pinned_version, accepted_downgrade, range_confirmed
         FROM subscription WHERE draft = 0 ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;
    let playback = export_playback(&state.db).await?;
    let episodes = sqlx::query_as::<_, EpisodeProgressRow>(
        "SELECT anime_id, episode_key, bgm_episode_id, position, duration, finished, seq, updated_at FROM episode_progress ORDER BY anime_id, episode_key",
    )
    .fetch_all(&state.db)
    .await?;
    let danmaku = sqlx::query_as::<_, DanmakuRow>(
        "SELECT anime_id, episode_key, time, mode, color, text, created_at FROM danmaku_local ORDER BY anime_id, episode_key, time, id",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(ExportData {
        format: EXPORT_FORMAT.into(),
        version: EXPORT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        exported_at: chrono::Utc::now().to_rfc3339(),
        settings,
        anime,
        series,
        subscriptions,
        playback,
        episodes,
        danmaku,
    })
}

async fn export_playback(db: &sqlx::SqlitePool) -> AppResult<Vec<PlaybackRow>> {
    Ok(sqlx::query_as::<_, PlaybackRow>(
        "WITH candidates AS (
           SELECT m.anime_id, m.episode, p.position, p.duration, p.finished, p.updated_at, p.marked_at, p.reset, m.id
           FROM playback_history p JOIN media_file m ON m.id = p.media_file_id
           WHERE m.anime_id IS NOT NULL AND m.episode IS NOT NULL
           UNION ALL
           SELECT anime_id, episode, position, duration, finished, updated_at, marked_at, reset, 0 FROM pending_playback
         ), ranked AS (
           SELECT *, ROW_NUMBER() OVER (PARTITION BY anime_id, episode
              ORDER BY COALESCE(marked_at, updated_at) DESC, reset DESC, id DESC) AS rank FROM candidates
         )
         SELECT anime_id, episode, position, duration, finished, updated_at, marked_at, reset FROM ranked WHERE rank = 1 ORDER BY anime_id, episode",
    )
    .fetch_all(db)
    .await?)
}

/// 导入：设置覆盖（保留本机目录与代理），订阅只新增不覆盖，观看进度取较新的一方
pub async fn import_data(state: &Host, data: Value) -> AppResult<ImportReport> {
    let data: ExportData =
        serde_json::from_value(data).map_err(|e| AppError::validation_t("data", "importInvalid", &[], format!("不是 AniNest 导出的文件：{e}")))?;
    if data.format != EXPORT_FORMAT {
        return Err(AppError::validation_t("data", "importInvalid", &[], "不是 AniNest 导出的文件"));
    }
    if data.version > EXPORT_VERSION {
        return Err(AppError::validation_t("data", "importTooNew", &[], "导出文件来自更新的版本，请先升级 AniNest"));
    }
    let mut report = ImportReport::default();

    let _effects = state.gate.begin_change().await;
    let mut guard = state.settings.write().await;
    let prepared_settings = if let Some(incoming) = data.settings.as_object().filter(|o| !o.is_empty()) {
        let mut merged = serde_json::to_value(&*guard)?;
        for section in IMPORT_SECTIONS {
            let (Some(src), Some(dst)) = (
                incoming.get(section).and_then(Value::as_object),
                merged.get_mut(section).and_then(Value::as_object_mut),
            ) else {
                continue;
            };
            for (k, v) in src {
                if LOCAL_ONLY.contains(&(section, k.as_str())) {
                    continue;
                }
                if dst.contains_key(k) {
                    dst.insert(k.clone(), v.clone());
                }
            }
        }
        let next: Settings =
            serde_json::from_value(merged).map_err(|e| AppError::validation_t("data", "importInvalid", &[], format!("导出文件里的设置无效：{e}")))?;
        let next = next.normalized()?;
        let network = super::settings::prepare(state, &guard, &next)?;
        Some((next, network))
    } else {
        None
    };

    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    for a in &data.anime {
        sqlx::query(
            "INSERT INTO anime (id, name, name_cn, cover, air_date, air_weekday, eps, score, platform, aliases)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(id) DO NOTHING",
        )
        .bind(a.id)
        .bind(&a.name)
        .bind(&a.name_cn)
        .bind(&a.cover)
        .bind(&a.air_date)
        .bind(a.air_weekday)
        .bind(a.eps)
        .bind(a.score)
        .bind(&a.platform)
        .bind(&a.aliases)
        .execute(&mut *tx)
        .await?;
    }
    for row in &data.series {
        sqlx::query(
            "INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season, episode_offset, version, film_title)
             SELECT id, ?, ?, ?, ?, ?, ?, ?, ? FROM anime WHERE id = ?
             ON CONFLICT(anime_id) DO NOTHING",
        )
        .bind(row.root_id)
        .bind(&row.root_name)
        .bind(&row.root_name_cn)
        .bind(&row.root_air_date)
        .bind(row.season)
        .bind(row.episode_offset)
        .bind(i64::from(row.version).min(crate::library::series::RESOLVER_VERSION))
        .bind(&row.film_title)
        .bind(row.anime_id)
        .execute(&mut *tx)
        .await?;
    }
    for s in &data.subscriptions {
        let known: Option<(i64,)> = sqlx::query_as("SELECT id FROM anime WHERE id = ?")
            .bind(s.anime_id)
            .fetch_optional(&mut *tx)
            .await?;
        if known.is_none() {
            report.subscriptions_skipped += 1;
            continue;
        }
        let status = if s.status == "paused" || s.archived_at.is_some() {
            "paused"
        } else {
            "active"
        };
        let added = sqlx::query(
            "INSERT INTO subscription (anime_id, status, custom_feed_url, keyword, group_name, resolution, subtitle, include_words, exclude_words, episode_offset, start_episode, skipped_episodes, include_any, archived_at, pinned_version, accepted_downgrade, range_confirmed)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(anime_id) DO NOTHING",
        )
        .bind(s.anime_id)
        .bind(status)
        .bind(&s.custom_feed_url)
        .bind(&s.keyword)
        .bind(&s.group_name)
        .bind(&s.resolution)
        .bind(&s.subtitle)
        .bind(&s.include_words)
        .bind(&s.exclude_words)
        .bind(s.episode_offset)
        .bind(s.start_episode)
        .bind(&s.skipped_episodes)
        .bind(s.include_any)
        .bind(&s.archived_at)
        .bind(s.group_name.as_ref().and(s.pinned_version.as_ref()))
        .bind(&s.accepted_downgrade)
        .bind(s.range_confirmed.unwrap_or(true))
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if added > 0 {
            report.subscriptions_added += 1;
        } else {
            report.subscriptions_skipped += 1;
        }
    }
    for p in &data.playback {
        sqlx::query(
            "INSERT INTO pending_playback (anime_id, episode, position, duration, finished, updated_at, marked_at, reset)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(anime_id, episode) DO UPDATE SET position = excluded.position, duration = excluded.duration,
                finished = excluded.finished, updated_at = excluded.updated_at, marked_at = excluded.marked_at, reset = excluded.reset
             WHERE COALESCE(pending_playback.marked_at, pending_playback.updated_at) < COALESCE(excluded.marked_at, excluded.updated_at)",
        )
        .bind(p.anime_id)
        .bind(p.episode)
        .bind(if p.reset { 0.0 } else { p.position })
        .bind(if p.reset { None } else { p.duration })
        .bind(!p.reset && p.finished)
        .bind(&p.updated_at)
        .bind(&p.marked_at)
        .bind(p.reset)
        .execute(&mut *tx)
        .await?;
    }
    for e in &data.episodes {
        // 剧集键不合法的跳过；只恢复本机已有条目的番剧，取较新的一方
        if crate::library::progress::EpisodeKey::parse(&e.episode_key).is_err() {
            continue;
        }
        let restored = sqlx::query(
            "INSERT INTO episode_progress (anime_id, episode_key, bgm_episode_id, position, duration, finished, seq, updated_at)
             SELECT ?, ?, ?, ?, ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM anime WHERE id = ?)
             ON CONFLICT(anime_id, episode_key) DO UPDATE SET bgm_episode_id = COALESCE(excluded.bgm_episode_id, episode_progress.bgm_episode_id),
                position = excluded.position, duration = excluded.duration, finished = excluded.finished,
                seq = MAX(excluded.seq, episode_progress.seq), updated_at = excluded.updated_at
             WHERE episode_progress.updated_at < excluded.updated_at",
        )
        .bind(e.anime_id)
        .bind(&e.episode_key)
        .bind(e.bgm_episode_id)
        .bind(e.position)
        .bind(e.duration)
        .bind(e.finished)
        .bind(e.seq)
        .bind(&e.updated_at)
        .bind(e.anime_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        report.episodes_restored += restored;
    }
    // v1 只有按文件导出的进度。消费待恢复记录前，同步比剧集和本机各版本都新的记录。
    // 手动标记按 marked_at 比较，写入序号使用本机时间，拒绝导入前在途的播放回调。
    report.episodes_restored += sqlx::query(
        "INSERT INTO episode_progress (anime_id, episode_key, position, duration, finished, seq, updated_at)
         SELECT p.anime_id, 'ep:' || p.episode, p.position, p.duration, p.finished, ?, COALESCE(p.marked_at, p.updated_at)
         FROM pending_playback p JOIN anime a ON a.id = p.anime_id
         WHERE NOT EXISTS (
             SELECT 1 FROM media_file m JOIN playback_history h ON h.media_file_id = m.id
             WHERE m.anime_id = p.anime_id AND m.episode = p.episode
               AND COALESCE(h.marked_at, h.updated_at) >= COALESCE(p.marked_at, p.updated_at)
         )
         ON CONFLICT(anime_id, episode_key) DO UPDATE SET position = excluded.position, duration = excluded.duration,
             finished = excluded.finished, seq = MAX(episode_progress.seq + 1, excluded.seq), updated_at = excluded.updated_at
         WHERE episode_progress.updated_at < excluded.updated_at",
    )
    .bind(crate::library::progress::host_seq())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    report.playback_restored = crate::library::service::Library::restore_pending(&mut tx, None).await?;
    for d in &data.danmaku {
        // 与发送时同样校验；坏行跳过，相同的弹幕（含发送时刻）不重复导入
        let (Ok(key), Ok(mode), Ok(color)) = (
            crate::library::progress::EpisodeKey::parse(&d.episode_key),
            u8::try_from(d.mode),
            u32::try_from(d.color),
        ) else {
            continue;
        };
        let Ok(c) = crate::danmaku::normalize(d.time, mode, color, &d.text) else {
            continue;
        };
        report.danmaku_restored += sqlx::query(
            "INSERT OR IGNORE INTO danmaku_local (anime_id, episode_key, time, mode, color, text, created_at)
             SELECT ?, ?, ?, ?, ?, ?, ? WHERE EXISTS (SELECT 1 FROM anime WHERE id = ?)",
        )
        .bind(d.anime_id)
        .bind(key.to_string())
        .bind(c.time)
        .bind(i64::from(c.mode))
        .bind(i64::from(c.color))
        .bind(&c.text)
        .bind(d.created_at)
        .bind(d.anime_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    }
    let launch_changed = if let Some((next, _)) = &prepared_settings {
        crate::config::save_imported_settings(&mut tx, next).await?;
        let changed = guard.general.launch_at_login != next.general.launch_at_login;
        if changed {
            state.platform().set_launch_at_login(next.general.launch_at_login)?;
        }
        changed
    } else {
        false
    };
    if let Err(e) = tx.commit().await {
        if launch_changed && let Err(rollback) = state.platform().set_launch_at_login(guard.general.launch_at_login) {
            tracing::error!(error = %rollback, "回滚开机启动设置失败");
        }
        return Err(e.into());
    }
    if let Some((next, network)) = prepared_settings {
        super::settings::publish(state, &mut guard, next, network).await;
        report.settings = true;
    }
    drop(guard);
    tracing::info!(?report, "已导入数据");
    if report.subscriptions_added > 0 {
        state.emit(EVENT_SUBSCRIPTIONS_CHANGED);
        state.trigger_refresh();
    }
    if report.playback_restored > 0 || report.episodes_restored > 0 {
        state.emit(crate::downloader::runner::EVENT_LIBRARY_CHANGED);
    }
    Ok(report)
}

/// 首次运行：没有保存过设置、没有订阅，也没完成过引导
pub async fn detect_first_run(db: &sqlx::SqlitePool) -> AppResult<bool> {
    let (n,): (i64,) =
        sqlx::query_as("SELECT (SELECT COUNT(*) FROM app_settings WHERE key IN ('settings', ?)) + (SELECT COUNT(*) FROM subscription WHERE draft = 0)")
            .bind(ONBOARDING_KEY)
            .fetch_one(db)
            .await?;
    Ok(n == 0)
}

pub async fn complete_onboarding(state: &Host) -> AppResult<()> {
    sqlx::query("INSERT INTO app_settings (key, value) VALUES (?, '1') ON CONFLICT(key) DO NOTHING")
        .bind(ONBOARDING_KEY)
        .execute(&state.db)
        .await?;
    state.onboarding.store(false, Ordering::Relaxed);
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    /// `off`（官方 bgm.tv）或备用源 ID，与设置里的 `bangumiMirror` 一致
    pub mirror: &'static str,
    pub ok: bool,
    pub latency_ms: u64,
    pub error: Option<String>,
    /// 连不上或超时（区别于连上了但返回内容不对、服务端出错）
    #[serde(skip)]
    unreachable: bool,
}

/// 网络检测：分别请求官方 Bangumi 与两个预设备用源（走当前代理），引导页据此推荐
pub async fn test_network(state: &Host) -> AppResult<Vec<Probe>> {
    use crate::providers::bangumi::HEALTH_PATH;
    const TARGETS: [(&str, &str); 3] = [
        ("off", "https://api.bgm.tv"),
        ("bgmLat", "https://api.bgm.lat"),
        ("anibt", "https://bgmapi.anibt.net"),
    ];
    let probe = |(mirror, host): (&'static str, &'static str)| async move {
        let started = Instant::now();
        let url = format!("{host}{HEALTH_PATH}");
        let result = tokio::time::timeout(Duration::from_secs(8), state.http.try_get_text(&url)).await;
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let unreachable = matches!(
            &result,
            Err(_)
                | Ok(Err(crate::providers::http::Failure {
                    kind: crate::providers::http::FailKind::Unreachable,
                    ..
                }))
        );
        let error = match result {
            Ok(Ok(body)) if serde_json::from_str::<serde_json::Value>(&body).is_ok_and(|v| v["id"].is_i64()) => None,
            Ok(Ok(_)) => Some("unexpected response".to_owned()),
            Ok(Err(f)) => Some(f.error.to_string()),
            Err(_) => Some("timeout".to_owned()),
        };
        Probe {
            mirror,
            ok: error.is_none(),
            latency_ms,
            error,
            unreachable,
        }
    };
    // 三个请求并发
    let (a, b, c) = tokio::join!(probe(TARGETS[0]), probe(TARGETS[1]), probe(TARGETS[2]));
    // 检测结果同步给数据源：官方连不上时，选了备用源之后的请求与封面直接先走备用源；
    // 连上了但内容不对只算这次检测不通过，不当作网络不通
    if a.ok || a.unreachable {
        state.bangumi.set_official_reachable(a.ok);
    }
    Ok(vec![a, b, c])
}

/// 去掉日志与设置里的敏感信息：链接里的账号密码、令牌类查询参数、用户主目录名
pub fn redact(text: &str) -> String {
    use std::sync::LazyLock;
    static CREDS: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"://[^/\s:@]+:[^/\s@]+@").expect("regex"));
    static PARAMS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)\b(passkey|token|apikey|api_key|key|auth|sign|secret|password|pwd|uid)=[^&\s\x22']+").expect("regex"));
    static HOMES: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)([\\/](?:Users|home)[\\/])[^\\/\s\x22']+").expect("regex"));
    let t = CREDS.replace_all(text, "://***:***@");
    let t = PARAMS.replace_all(&t, "$1=***");
    HOMES.replace_all(&t, "${1}***").into_owned()
}

/// 读取最近的日志：最新的若干文件，总共不超过 `max_bytes`（取每个文件的末尾）
fn recent_logs(dir: &std::path::Path, max_bytes: usize) -> String {
    let Ok(entries) = std::fs::read_dir(dir) else { return String::new() };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("aninest"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    // 修改时间相同（Windows 上连续写入的文件常见）时按文件名（含日期）排，较新的在前
    files.sort_by(|a, b| b.cmp(a));
    let mut out = Vec::new();
    let mut budget = max_bytes;
    for (_, path) in files.into_iter().take(3) {
        if budget == 0 {
            break;
        }
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let tail = &bytes[bytes.len().saturating_sub(budget)..];
        budget -= tail.len();
        out.push(format!(
            "----- {} -----\n{}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            String::from_utf8_lossy(tail)
        ));
    }
    out.reverse();
    out.join("\n")
}

/// 诊断信息（纯文本，方便贴到 issue）：版本、平台、运行状态、脱敏设置与最近日志
pub async fn get_diagnostics(state: &Host) -> AppResult<String> {
    let settings = serde_json::to_string_pretty(&secret::redacted(&*state.settings.read().await))?;
    let engine = serde_json::to_string(&state.engine.status().await)?;
    let count = |sql: &'static str| async move { sqlx::query_scalar::<_, i64>(sql).fetch_one(&state.db).await.unwrap_or(-1) };
    let counts = json!({
        "subscriptions": count("SELECT COUNT(*) FROM subscription WHERE draft = 0").await,
        "subscriptionsWithError": count("SELECT COUNT(*) FROM subscription WHERE draft = 0 AND last_error IS NOT NULL").await,
        "downloads": count("SELECT COUNT(*) FROM download_task").await,
        "downloadsWithError": count("SELECT COUNT(*) FROM download_task WHERE state = 'error'").await,
        "mediaFiles": count("SELECT COUNT(*) FROM media_file").await,
    });
    let migration = count("SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations").await;
    let backups: Vec<String> = std::fs::read_dir(&state.paths.backups)
        .map(|it| it.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    let logs_dir = state.paths.logs.clone();
    let logs = tokio::task::spawn_blocking(move || recent_logs(&logs_dir, 512 * 1024))
        .await
        .unwrap_or_default();
    let text = format!(
        "AniNest 诊断信息 / Diagnostics\n\
         生成时间 Generated: {now}\n\
         版本 Version: {version}\n\
         形态 Mode: {mode}\n\
         系统 OS: {os} {arch}\n\
         数据目录 Data dir: {data}\n\
         数据库迁移 Migration: {migration}\n\
         下载内核 Engine: {engine}\n\
         统计 Counts: {counts}\n\
         备份 Backups: {backups:?}\n\n\
         ===== 设置 Settings =====\n{settings}\n\n\
         ===== 最近日志 Recent logs =====\n{logs}\n",
        now = chrono::Local::now().to_rfc3339(),
        version = env!("CARGO_PKG_VERSION"),
        mode = if cfg!(all(feature = "desktop", not(target_os = "android"))) {
            "desktop"
        } else {
            "server"
        },
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        data = state.paths.root.display(),
    );
    Ok(redact(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_secrets() {
        let s = redact(
            "proxy http://bob:hunter2@127.0.0.1:7890 rss https://pt.example/rss?passkey=abc123&x=1 \
             token=zzz path C:\\Users\\Alice\\AppData /home/bob/media /Users/carol/Movies",
        );
        assert!(!s.contains("hunter2") && !s.contains("bob:"), "{s}");
        assert!(!s.contains("abc123") && s.contains("x=1"), "{s}");
        assert!(!s.contains("zzz"), "{s}");
        assert!(!s.contains("Alice") && !s.contains("carol") && !s.contains("/home/bob"), "{s}");
    }

    #[test]
    fn export_settings_skips_local_sections() {
        let mut s = Settings::default();
        s.network.proxy_url = "http://u:p@127.0.0.1:1".into();
        s.general.watch_mode = crate::config::WatchMode::Online;
        let v = export_settings(&s);
        assert!(v["general"].get("watchMode").is_none(), "业务模式由目标宿主决定");
        assert!(v.get("storage").is_none());
        assert!(v.get("diagnostics").is_none());
        assert!(v["network"].get("proxyUrl").is_none());
        assert!(v.get("general").is_some());
    }

    #[test]
    fn reads_tail_of_recent_logs() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("aninest.2026-01-01.log"), "old line\n").unwrap();
        std::fs::write(tmp.path().join("aninest.2026-01-02.log"), "0123456789").unwrap();
        let text = recent_logs(tmp.path(), 4);
        assert!(text.contains("6789"));
        assert!(!text.contains("0123"));
    }

    #[tokio::test]
    async fn import_roundtrip_through_db() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("a.db")).await.unwrap();
        assert!(detect_first_run(&db).await.unwrap());
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn) VALUES (1, 'A', '甲');
             INSERT INTO subscription (anime_id, keyword, status, range_confirmed) VALUES (1, '甲', 'paused', 0);
             INSERT INTO media_file (id, anime_id, title, episode, path, size, source) VALUES
                (10, 1, '甲', 3, '/x/甲 03.mkv', 1, 'download'), (11, 1, '甲', 3, '/x/甲 03.mp4', 1, 'import');
             INSERT INTO playback_history (media_file_id, position, duration, finished, updated_at) VALUES
                (10, 27, 1200, 0, '2025-12-31 00:00:00'), (11, 42.5, 1400, 0, '2026-01-01 00:00:00');",
        )
        .execute(&db)
        .await
        .unwrap();
        assert!(!detect_first_run(&db).await.unwrap());
        let subs = sqlx::query_as::<_, SubscriptionRow>(
            "SELECT anime_id, status, custom_feed_url, keyword, group_name, resolution, subtitle, include_words, exclude_words, episode_offset, start_episode, skipped_episodes, include_any, archived_at, pinned_version, accepted_downgrade, range_confirmed FROM subscription",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].status, "paused");
        assert_eq!(subs[0].range_confirmed, Some(false), "范围待确认随备份导出");
        let playback = export_playback(&db).await.unwrap();
        assert_eq!(playback.len(), 1);
        assert_eq!(playback[0].episode, 3);
        assert!((playback[0].position - 42.5).abs() < f64::EPSILON);

        let library = crate::library::service::Library { db: &db };
        library.set_watched(&[10], true, false).await.unwrap();
        assert_eq!(library.file(10).await.unwrap().played_at.as_deref(), Some("2025-12-31 00:00:00"));
        let playback = export_playback(&db).await.unwrap();
        assert_eq!((playback[0].position, playback[0].duration, playback[0].finished), (0.0, Some(1200.0), true));
        assert_eq!(playback[0].updated_at, "2025-12-31 00:00:00");
        assert!(playback[0].marked_at.is_some());

        sqlx::query("UPDATE media_file SET missing = 1 WHERE id = 11").execute(&db).await.unwrap();
        library.set_watched(&[10], false, true).await.unwrap();
        let cleared = export_playback(&db).await.unwrap();
        assert!(cleared[0].reset && !cleared[0].finished);
        assert_eq!(library.file(11).await.unwrap().position, None);
    }

    #[tokio::test]
    async fn newer_v1_reset_restores_shared_progress() {
        use crate::library::progress::{self, EpisodeKey};
        let tmp = tempfile::tempdir().unwrap();
        let host = crate::commands::subscription::tests::host(tmp.path()).await;
        sqlx::raw_sql(
            "INSERT INTO anime(id,name) VALUES(1,'A');
             INSERT INTO subscription(anime_id) VALUES(1);
             INSERT INTO media_file(id,anime_id,title,episode,path,size,source) VALUES(1,1,'A',1,'test.mp4',1,'import');
             INSERT INTO episode_progress(anime_id,episode_key,finished,updated_at) VALUES(1,'ep:1',1,'2026-01-02 00:00:00');",
        )
        .execute(&host.db)
        .await
        .unwrap();
        let backup = |marked| {
            json!({
                "format": EXPORT_FORMAT, "version": 1, "appVersion": "0.6.3", "exportedAt": "2026-01-03T00:00:00Z",
                "settings": {}, "anime": [], "subscriptions": [], "playback": [{
                    "animeId":1, "episode":1, "position":0, "finished":false, "updatedAt":"2025-01-01 00:00:00",
                    "markedAt":marked, "reset":true
                }]
            })
        };
        import_data(&host, backup("2026-01-01 00:00:00")).await.unwrap();
        assert!(progress::of_anime(&host.db, 1).await.unwrap()["ep:1"].finished);
        let stale = progress::host_seq();
        import_data(&host, backup("2026-01-03 00:00:00")).await.unwrap();
        assert!(!progress::save(&host.db, 1, &EpisodeKey::main(1), 0., None, true, stale).await.unwrap());
        assert!(!progress::of_anime(&host.db, 1).await.unwrap()["ep:1"].finished);
        let reset: bool = sqlx::query_scalar("SELECT reset FROM playback_history WHERE media_file_id = 1")
            .fetch_one(&host.db)
            .await
            .unwrap();
        assert!(reset);
        let subs = super::super::dispatch(&host, "list_subscriptions", json!({})).await.unwrap();
        assert_eq!(subs[0]["watchedCount"], 0);
    }

    #[test]
    fn reads_v1_export_without_episode_progress() {
        let v1 = json!({
            "format": EXPORT_FORMAT, "version": 1, "appVersion": "0.6.3", "exportedAt": "2026-01-01T00:00:00Z",
            "settings": {}, "anime": [], "subscriptions": [], "playback": []
        });
        let data: ExportData = serde_json::from_value(v1).unwrap();
        assert!(data.episodes.is_empty());
        let row = json!({
            "format": EXPORT_FORMAT, "version": 2, "appVersion": "0.7.0", "exportedAt": "2026-01-01T00:00:00Z",
            "settings": {}, "anime": [], "subscriptions": [], "playback": [],
            "episodes": [{ "animeId": 1, "episodeKey": "ep:2", "bgmEpisodeId": null, "position": 12.0, "duration": 1400.0, "finished": false, "seq": 5, "updatedAt": "2026-01-01 00:00:00" }]
        });
        let data: ExportData = serde_json::from_value(row).unwrap();
        assert_eq!(data.episodes[0].episode_key, "ep:2");
    }
}
