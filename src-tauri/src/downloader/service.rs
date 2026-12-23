//! 下载任务：入队、去重、提交到引擎、状态同步、完成后整理到媒体库。

use std::path::{Path, PathBuf};

use serde::Serialize;
use sqlx::{FromRow, SqlitePool};

use super::engine::{DownloadEngine, TorrentInfo, TorrentSource, TorrentState, validate_torrent_bytes};
use crate::config::Settings;
use crate::core::{AppError, AppResult};
use crate::library::fsutil::{Placed, discard, ext_of, is_subtitle, is_video, place, stale_siblings, subtitle_lang, subtitle_path};
use crate::library::series::Folder;
use crate::library::service::Library;
use crate::providers::http::Http;
use crate::providers::release_parser::parse_title;
use crate::subscription::numbering::{EpisodeRange, Numbering};

const MAX_ATTEMPTS: i64 = 5;
/// 派发时发现与另一条任务是同一个种子：内容已由那条任务下载
const DUPLICATE_TORRENT: &str = "与另一个下载任务是同一个种子，无需重复下载";

#[derive(Debug, Clone, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DownloadTask {
    pub id: i64,
    pub anime_id: Option<i64>,
    pub episode: Option<i64>,
    pub title: String,
    pub state: String,
    pub progress: f64,
    pub size: Option<i64>,
    pub downloaded: i64,
    pub dl_speed: i64,
    pub up_speed: i64,
    pub eta: Option<i64>,
    pub error: Option<String>,
    pub organized: bool,
    /// 整理到媒体库失败或部分失败的原因
    pub organize_error: Option<String>,
    /// 整理提示，例如替换了同一集的旧文件
    pub organize_note: Option<String>,
    /// 无人做种被自动换源：任务保留作记录，不能重试（旧版本的换源方式，现仅用于没有进度的合集）
    pub superseded: bool,
    /// 下载停滞已追加其他版本并行下载的来源（不再是这一集选中的版本）：先下完的版本留下，另一个连同文件移除
    pub racing: bool,
    /// 并行下载中：与之同时下载这一集的主任务 ID（界面合并为一个条目）
    pub race_with: Option<i64>,
    /// 超出同时下载数，在内核队列中排队等待（`state` 仍为 downloading）
    pub queued: bool,
    /// 等待资源：长时间几乎没有进度，已让出同时下载名额，后台继续找资源（见 [`Downloads::update_parking`]）
    pub parked: bool,
    pub created_at: String,
    pub completed_at: Option<String>,
    pub anime_title: Option<String>,
    pub cover: Option<String>,
    /// 订阅下载的单集任务：可以「重置导入」
    pub resettable: bool,
    /// 自动下载关闭（在线追番模式、保存位置不可用）时被暂停，恢复后自动继续
    #[sqlx(default)]
    pub policy_paused: bool,
    /// 在线模式下取消追番后保留的任务：不再自动调度，只能手动管理
    #[sqlx(default)]
    pub detached: bool,
    /// 媒体库目录：续作与第一季共用系列目录（见 [`crate::library::series`]）
    #[serde(skip)]
    pub folder_title: Option<String>,
    #[serde(skip)]
    pub folder_year: Option<String>,
    #[serde(skip)]
    pub folder_season: Option<i64>,
    #[serde(skip)]
    pub folder_offset: i64,
    #[serde(skip)]
    pub folder_film: Option<String>,
    #[serde(skip)]
    pub tag: String,
    #[serde(skip)]
    pub info_hash: Option<String>,
    #[serde(skip)]
    pub torrent_url: String,
    #[serde(skip)]
    pub save_path: String,
    #[serde(skip)]
    pub attempts: i64,
    #[serde(skip)]
    pub subscription_id: Option<i64>,
    #[serde(skip)]
    pub release_id: Option<i64>,
    /// 订阅的集数偏移（续作按总集数发布时），合集内逐个文件解析集数时使用
    #[serde(skip)]
    pub ep_offset: Option<i64>,
    #[serde(skip)]
    pub season_total: Option<i64>,
    #[serde(skip)]
    pub known_first: bool,
    #[serde(skip)]
    pub original_anime_title: Option<String>,
    #[serde(skip)]
    pub subscription_keyword: Option<String>,
    #[serde(skip)]
    pub release_episode: Option<i64>,
    #[serde(skip)]
    pub release_end: Option<i64>,
    #[serde(skip)]
    pub episode_pending: Option<bool>,
    #[serde(skip)]
    pub release_locked: Option<bool>,
    /// 本监测周期已下载的时长（秒，排队、暂停不计；并行下载时记在主任务上）
    #[serde(skip)]
    pub active_secs: i64,
    /// 本监测周期开始时的进度；为空表示尚未开始计
    #[serde(skip)]
    pub watch_progress: Option<f64>,
    /// 内核中的连接、做种与 tracker 状态（列表接口实时合并，不入库）
    #[sqlx(skip)]
    pub peers: Option<super::engine::PeerStats>,
    /// 分享率（累计上传 / 大小），随 `peers` 一起合并
    #[sqlx(skip)]
    pub ratio: Option<f64>,
}

/// 等待资源：占着名额下载满 5 分钟、下载不足 1 MiB（平均约 3.4 KiB/s）即让出名额
pub const PARK_AFTER_SECS: i64 = 5 * 60;
pub const PARK_MAX_GAIN: i64 = 1 << 20;
/// 等待资源的任务 1 分钟内下载达到 1 MiB（平均约 17 KiB/s）、且有空闲名额时回到队列
pub const UNPARK_WINDOW_SECS: i64 = 60;
pub const UNPARK_MIN_GAIN: i64 = 1 << 20;

/// 「等待资源」判定的状态：是否已让出名额，与当前计时窗口（已计秒数、窗口开始时的已下载字节）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Idle {
    pub parked: bool,
    pub secs: i64,
    pub mark: Option<i64>,
}

impl Idle {
    /// 按内核状态推进一轮。只在真正传输时计时：校验中、内核排队中、已下完时重新开始；
    /// 窗口刚开始（启动后、状态变化后）或已下载字节变少（跳过文件、校验失败）时从本轮的字节起算，不计本轮时间。
    /// `slot_free`：同时下载数还有空位；没有空位时等待资源的任务有速度也不回队列，免得把正在下载的任务挤去排队
    pub fn step(self, t: &TorrentInfo, is_extra: bool, slot_free: bool, elapsed: i64) -> Self {
        let restart = |parked| Self {
            parked,
            secs: 0,
            mark: Some(t.downloaded),
        };
        let idle = |parked| Self { parked, secs: 0, mark: None };
        if is_extra || t.finished {
            return idle(false);
        }
        // 未让出名额时只在占着名额传输时计时；已让出的不受内核队列管理，只看是否在传输
        let counting = t.state == TorrentState::Downloading && (self.parked || (t.managed && !t.queued));
        if !counting {
            return idle(self.parked);
        }
        let Some(mark) = self.mark.filter(|m| *m <= t.downloaded) else {
            return restart(self.parked);
        };
        let secs = self.secs + elapsed;
        let gain = t.downloaded - mark;
        if self.parked {
            if gain >= UNPARK_MIN_GAIN && slot_free {
                return restart(false);
            }
            if secs >= UNPARK_WINDOW_SECS {
                return restart(true);
            }
        } else if secs >= PARK_AFTER_SECS {
            return restart(gain < PARK_MAX_GAIN);
        }
        Self { secs, ..self }
    }
}

/// 零进度判定：一个周期内进度增加不足 1 个百分点、且总进度不足 10% 的来源视为无有效进度
pub const DEAD_MIN_GAIN: f64 = 0.01;
pub const DEAD_MAX_PROGRESS: f64 = 0.10;

/// 种子始终拿不到：派发重试用尽、从未进入内核（绑定 MAX_ATTEMPTS）。
/// 是否进过内核看 `dispatched_at`：`info_hash` 在入队时就可能从资源预先带上，不能用来判断
/// 最近一次失败须是确定性的（`dispatch_fatal`）：断网等临时故障重试用尽不算
const UNDISPATCHABLE: &str = "t.state = 'error' AND t.superseded = 0 AND t.dispatched_at IS NULL AND t.attempts >= ? AND t.dispatch_fatal = 1";

/// 下载彻底失败的提醒（同一任务只提醒一次，见 [`crate::notify`]）
fn notify_failed(t: &DownloadTask, reason: &str) {
    crate::notify::emit(crate::notify::Event::DownloadFailed {
        task_id: t.id,
        anime: t.anime_title.clone().unwrap_or_else(|| t.title.clone()),
        episode: t.episode,
        reason: reason.to_owned(),
    });
}

const TASK_SELECT: &str = "SELECT t.id, t.anime_id, t.episode, t.title, t.state, t.progress, t.size, t.downloaded, t.dl_speed, t.up_speed, t.eta, t.error,
    t.organized, t.organize_error, t.organize_note, t.superseded, t.racing,
    CASE WHEN t.racing = 1 AND t.completed_at IS NULL THEN (SELECT n.id FROM download_task n WHERE n.release_id = t.replaced_by AND n.id <> t.id
      AND n.racing = 0 AND n.superseded = 0 AND n.completed_at IS NULL ORDER BY n.id LIMIT 1) END AS race_with,
    t.engine_queued AS queued, t.parked, t.created_at, t.completed_at, COALESCE(NULLIF(a.name_cn, ''), a.name) AS anime_title, a.cover,
    COALESCE(NULLIF(sr.root_name_cn, ''), NULLIF(sr.root_name, ''), NULLIF(a.name_cn, ''), a.name) AS folder_title,
    substr(CASE WHEN sr.root_name IS NULL THEN a.air_date ELSE sr.root_air_date END, 1, 4) AS folder_year, sr.season AS folder_season, COALESCE(sr.episode_offset, 0) AS folder_offset,
    sr.film_title AS folder_film, t.tag, t.info_hash, t.torrent_url, t.save_path, t.attempts, t.subscription_id, t.release_id,
    COALESCE(s.episode_offset, s.auto_offset) AS ep_offset,
    a.eps AS season_total, COALESCE(s.auto_offset = 0, 0) AS known_first, a.name AS original_anime_title, s.keyword AS subscription_keyword, r.episode AS release_episode, r.ep_to AS release_end, r.episode_pending, r.locked AS release_locked, t.active_secs, t.watch_progress, t.policy_paused, t.detached,
    (t.subscription_id IS NOT NULL AND COALESCE(r.is_batch, 0) = 0 AND COALESCE(r.episode, t.episode) IS NOT NULL
      AND COALESCE(r.ep_to, r.episode, t.episode) = COALESCE(r.episode, t.episode)) AS resettable
    FROM download_task t LEFT JOIN anime a ON a.id = t.anime_id LEFT JOIN anime_series sr ON sr.anime_id = t.anime_id LEFT JOIN release r ON r.id = t.release_id
    LEFT JOIN subscription s ON s.id = t.subscription_id";

/// 内核状态 → 任务状态
pub fn map_state(t: &TorrentInfo) -> &'static str {
    match &t.state {
        TorrentState::Error(_) => "error",
        TorrentState::Paused if t.finished => "completed",
        TorrentState::Paused => "paused",
        TorrentState::Seeding => "seeding",
        TorrentState::Finished => "completed",
        TorrentState::Checking | TorrentState::Downloading => "downloading",
    }
}

pub struct Downloads<'a> {
    pub db: &'a SqlitePool,
}

impl Downloads<'_> {
    pub async fn list(&self) -> AppResult<Vec<DownloadTask>> {
        Ok(sqlx::query_as::<_, DownloadTask>(sqlx::AssertSqlSafe(format!(
            "{TASK_SELECT} ORDER BY CASE WHEN t.state = 'downloading' AND t.engine_queued = 0 AND t.parked = 0 THEN 0
             WHEN t.state = 'downloading' AND t.engine_queued = 0 THEN 1 WHEN t.state = 'downloading' THEN 2
             WHEN t.state = 'queued' THEN 3 WHEN t.state = 'paused' THEN 4 WHEN t.state = 'error' THEN 5 ELSE 6 END, t.created_at DESC, t.subscription_id, t.episode IS NULL, t.episode, t.id LIMIT 500"
        )))
        .fetch_all(self.db)
        .await?)
    }

    pub async fn get(&self, id: i64) -> AppResult<DownloadTask> {
        sqlx::query_as::<_, DownloadTask>(sqlx::AssertSqlSafe(format!("{TASK_SELECT} WHERE t.id = ?")))
            .bind(id)
            .fetch_optional(self.db)
            .await?
            .ok_or(AppError::NotFound)
    }

    /// 为选中的资源建立下载任务（幂等；相同 info_hash 只下载一次）。
    /// 按集数升序建立任务：派发与下载引擎的排队都依任务 ID 先后，第 1 集应最先下载。
    pub async fn enqueue_selected(&self, download_dir: &Path) -> AppResult<usize> {
        let candidates: Vec<(i64, Option<String>)> = sqlx::query_as(
            "SELECT r.id, r.info_hash FROM release r JOIN subscription s ON s.id = r.subscription_id
             JOIN anime a ON a.id=s.anime_id
             WHERE (r.locked=1 OR (s.download_hold=0 AND (s.range_confirmed=1 OR a.eps BETWEEN 1 AND ?))) AND r.status = 'selected' AND r.episode_pending = 0 AND s.status = 'active'
               AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.release_id = r.id)
             ORDER BY r.subscription_id, r.episode IS NULL, r.episode, r.id",
        )
        .bind(crate::core::policy::RANGE_REQUIRED_OVER)
        .fetch_all(self.db)
        .await?;
        if candidates.is_empty() {
            return Ok(0);
        }
        // 同一批任务共用一个建立时间：列表先按建立时间、再按集数排序，
        // 逐条取 CURRENT_TIMESTAMP（精确到秒）时，跨过整秒的一批会被拆开，第 1 集排到后面
        let batch_at: String = sqlx::query_scalar("SELECT CURRENT_TIMESTAMP").fetch_one(self.db).await?;
        let mut added = 0;
        for (release_id, hash) in candidates {
            // 逐条插入，使同一批次内相同 info_hash 的资源也能去重
            let res = sqlx::query(
                "INSERT INTO download_task (release_id, subscription_id, anime_id, episode, title, torrent_url, info_hash, tag, save_path, size, created_at)
                 SELECT r.id, r.subscription_id, s.anime_id, r.episode, r.title, r.torrent_url, r.info_hash, 'aninest-' || r.id, ?, r.size, ?
                 FROM release r JOIN subscription s ON s.id = r.subscription_id
                 WHERE r.id = ? AND r.status = 'selected' AND r.episode_pending = 0 AND s.status = 'active'
                   AND NOT EXISTS (SELECT 1 FROM download_task t WHERE t.release_id = r.id)
                   AND (? IS NULL OR NOT EXISTS (SELECT 1 FROM download_task t WHERE t.info_hash = ?))",
            )
            // 每个任务一个独立目录：不同种子的同名文件互不覆盖，删除文件也只动本任务目录
            .bind(download_dir.join(format!("aninest-{release_id}")).to_string_lossy().as_ref())
            .bind(&batch_at)
            .bind(release_id)
            .bind(&hash)
            .bind(&hash)
            .execute(self.db)
            .await?;
            added += res.rows_affected() as usize;
        }
        Ok(added)
    }

    /// 将排队任务提交到下载引擎；空间不足时保持排队并记录原因。
    /// `site_hosts` 是用户添加的资源站主机：来自它们或订阅自定义 RSS 所在主机的种子地址允许是局域网地址。
    #[cfg(test)]
    pub async fn dispatch(&self, engine: &dyn DownloadEngine, http: &Http, site_hosts: &[String]) -> AppResult<usize> {
        self.dispatch_guarded(engine, http, site_hosts, None).await
    }

    async fn has_dispatch_space(&self, t: &DownloadTask, verified: i64) -> AppResult<bool> {
        let need = t.size.unwrap_or(0).saturating_sub(verified).max(0) as u64 + (512 << 20);
        std::fs::create_dir_all(&t.save_path).ok();
        if let Ok(free) = fs4::available_space(&t.save_path)
            && free < need
        {
            let updated = sqlx::query("UPDATE download_task SET error = ? WHERE id = ? AND state = 'queued' AND detached = 0 AND dispatching = 0")
                .bind(format!("磁盘空间不足（剩余 {} MB）", free >> 20))
                .bind(t.id)
                .execute(self.db)
                .await?;
            if updated.rows_affected() > 0 {
                crate::notify::emit(crate::notify::Event::DiskLow { free_mb: free >> 20 });
            }
            return Ok(false);
        }
        Ok(true)
    }

    pub(super) async fn dispatch_guarded(
        &self,
        engine: &dyn DownloadEngine,
        http: &Http,
        site_hosts: &[String],
        policy: Option<(&crate::core::policy::Gate, u64)>,
    ) -> AppResult<usize> {
        // 上次因空间不足等原因留在队列里的任务排在后面，不挡住新任务
        let queued: Vec<DownloadTask> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{TASK_SELECT} WHERE t.state = 'queued' AND t.dispatching = 0 AND t.attempts < ? AND t.detached = 0
               AND (s.id IS NULL OR r.locked=1 OR (s.download_hold=0 AND (s.range_confirmed=1 OR a.eps BETWEEN 1 AND ?)))
               AND (r.id IS NULL OR (r.status <> 'ignored' AND r.episode_pending = 0))
               -- 并行下载的另一个来源已被用户暂停（整组暂停）：继续时再派发
               AND NOT EXISTS (SELECT 1 FROM download_task p WHERE p.racing = 1 AND p.replaced_by = t.release_id
                 AND p.state = 'paused' AND p.completed_at IS NULL)
             ORDER BY t.error IS NOT NULL, t.id LIMIT 20"
        )))
        .bind(MAX_ATTEMPTS)
        .bind(crate::core::policy::RANGE_REQUIRED_OVER)
        .fetch_all(self.db)
        .await?;
        let mut sent = 0;
        let started = std::time::Instant::now();
        for t in queued {
            // 慢速种子地址不要拖住同步与整理，剩下的下一轮再派发
            if started.elapsed() > std::time::Duration::from_secs(20) {
                break;
            }
            if t.info_hash.as_deref().is_some_and(crate::online::hash_in_use) {
                continue;
            }
            let mut effects = match policy {
                Some((gate, _)) => Some(gate.effects.read().await),
                None => None,
            };
            let stale = || policy.is_some_and(|(g, e)| !g.open() || g.epoch() != e);
            if stale() {
                break;
            }
            // 空间不足时留在队列，不要每轮都向资源站请求同一个种子。
            let probe = engine.probe_status(&t.save_path).await?;
            if !self.has_dispatch_space(&t, probe.as_ref().map_or(0, |p| p.verified)).await? {
                if probe.is_some() {
                    engine.probe_hold(&t.save_path, true).await?;
                }
                continue;
            }
            let bytes: AppResult<Option<Vec<u8>>> = if probe.is_some() || t.torrent_url.starts_with("magnet:") {
                Ok(None)
            } else {
                // 网络期间允许切换模式，认领前复核策略与剩余空间。
                drop(effects.take());
                let fetched = http.get_bytes(&t.torrent_url, self.trusted_source(&t, site_hosts).await).await;
                if let Some((gate, _)) = policy {
                    effects = Some(gate.effects.read().await);
                    if stale() {
                        break;
                    }
                }
                if !self.has_dispatch_space(&t, 0).await? {
                    continue;
                }
                fetched.and_then(|bytes| {
                    validate_torrent_bytes(&bytes)?;
                    Ok(Some(bytes))
                })
            };
            let _effects = effects;
            #[cfg(aninest_lt)]
            if crate::online::any_in_use()
                && let Ok(data) = &bytes
            {
                let hash = match (&probe, data) {
                    (Some(p), _) => Ok(p.hash.clone()),
                    (_, Some(b)) => super::lt::source_hash(b, ""),
                    (_, None) => super::lt::source_hash(&[], &t.torrent_url),
                };
                if hash.is_ok_and(|h| crate::online::hash_in_use(&h)) {
                    continue;
                }
            }
            // 原子认领：期间被删除或已被别处处理的任务跳过
            let claimed = sqlx::query(
                "UPDATE download_task SET attempts = attempts + 1, dispatching = 1
                 WHERE id = ? AND state = 'queued' AND detached = 0 AND dispatching = 0 AND attempts = ? AND torrent_url = ?
                   AND NOT EXISTS (SELECT 1 FROM release r JOIN subscription s ON s.id = r.subscription_id
                     JOIN anime a ON a.id = s.anime_id WHERE r.id = download_task.release_id
                     AND (r.status = 'ignored' OR r.episode_pending = 1 OR
                       (r.locked = 0 AND (s.download_hold = 1 OR (s.range_confirmed = 0 AND COALESCE(a.eps, 0) NOT BETWEEN 1 AND ?)))))",
            )
            .bind(t.id)
            .bind(t.attempts)
            .bind(&t.torrent_url)
            .bind(crate::core::policy::RANGE_REQUIRED_OVER)
            .execute(self.db)
            .await?;
            if claimed.rows_affected() == 0 {
                continue;
            }
            // Adopt only after normal ownership, disk, pause and policy checks.
            // The tag, queue accounting and resume data now belong to this task.
            let added = if let Some(p) = probe {
                match engine.probe_end(&t.save_path, super::engine::ProbeAction::Adopt(&t.tag)).await {
                    Ok(Some(hash)) => {
                        tracing::info!(id=t.id,release=?t.release_id,verified=p.verified,"正式下载接管测速连接");
                        Ok(hash)
                    }
                    Ok(None) => {
                        sqlx::query("UPDATE download_task SET dispatching=0, attempts=attempts-1 WHERE id=? AND state='queued' AND dispatching=1")
                            .bind(t.id)
                            .execute(self.db)
                            .await?;
                        continue;
                    }
                    Err(e) => Err(e),
                }
            } else {
                match bytes {
                    Ok(Some(data)) => engine.add(TorrentSource::File(&data), Path::new(&t.save_path), &t.tag).await,
                    Ok(None) => engine.add(TorrentSource::Magnet(&t.torrent_url), Path::new(&t.save_path), &t.tag).await,
                    Err(e) => Err(e),
                }
            };
            match added {
                Ok(hash) => {
                    let hash = hash.to_ascii_lowercase();
                    // 实际种子与另一条任务相同（两条资源指向同一种子）：不共享内核任务，避免删一条连带另一条
                    // 已换源的旧记录已从内核移除，不算归属者：由本任务接管这个种子
                    let owner: Option<(i64,)> = sqlx::query_as("SELECT id FROM download_task WHERE info_hash = ? AND id <> ? AND superseded = 0 LIMIT 1")
                        .bind(&hash)
                        .bind(t.id)
                        .fetch_optional(self.db)
                        .await?;
                    if owner.is_some() {
                        sqlx::query("UPDATE download_task SET state = 'error', info_hash = NULL, error = ?, dispatch_fatal = 0, dispatching = 0 WHERE id = ?")
                            .bind(DUPLICATE_TORRENT)
                            .bind(t.id)
                            .execute(self.db)
                            .await?;
                        // 资源地址里看不出种子（info_hash 为空）时记下实际的种子：之后换源挑候选能按同种子排除它，
                        // 不会再选上与正在下载的任务相同的种子
                        if let Some(release_id) = t.release_id {
                            sqlx::query("UPDATE release SET info_hash = ? WHERE id = ? AND info_hash IS NULL")
                                .bind(&hash)
                                .bind(release_id)
                                .execute(self.db)
                                .await?;
                        }
                        continue;
                    }
                    let updated = sqlx::query(
                        "UPDATE download_task SET state = 'downloading', error = NULL, info_hash = ?, dispatched_at = CURRENT_TIMESTAMP, dispatching = 0 WHERE id = ? AND state = 'queued'",
                    )
                    .bind(&hash)
                    .bind(t.id)
                    .execute(self.db)
                    .await?;
                    if updated.rows_affected() == 0 {
                        // 派发期间任务已被删除：撤回刚加入内核的种子，不留下无人管理的下载
                        tracing::info!(id = t.id, "任务在派发期间被删除，撤回内核任务");
                        if let Err(e) = engine.remove(&hash, true).await {
                            tracing::warn!(id = t.id, error = %e, "撤回内核任务失败");
                        }
                        continue;
                    }
                    sent += 1;
                }
                Err(e) => {
                    let state = if t.attempts + 1 >= MAX_ATTEMPTS { "error" } else { "queued" };
                    self.set_error(t.id, state, &e.to_string()).await?;
                    // 地址 4xx、不是有效种子等确定性失败才可能自动换源，网络故障不算
                    let fatal = matches!(e, AppError::Validation { .. });
                    sqlx::query("UPDATE download_task SET dispatch_fatal = ? WHERE id = ?")
                        .bind(fatal)
                        .bind(t.id)
                        .execute(self.db)
                        .await?;
                    // 重试用尽且不会自动换源：需要用户处理（确定性失败由换源流程决定要不要提醒）
                    if state == "error" && !fatal {
                        notify_failed(&t, &e.to_string());
                    }
                }
            }
        }
        Ok(sent)
    }

    /// 下载循环进入下一轮前，对齐已认领但未写回结果的任务。覆盖旧版留下的重试耗尽却仍排队的任务。
    pub async fn recover_interrupted_dispatch(&self, engine: &dyn DownloadEngine) -> AppResult<()> {
        let pending: Vec<(i64, String)> = sqlx::query_as("SELECT id, tag FROM download_task WHERE state = 'queued' AND (dispatching = 1 OR attempts >= ?)")
            .bind(MAX_ATTEMPTS)
            .fetch_all(self.db)
            .await?;
        if pending.is_empty() {
            return Ok(());
        }
        let torrents = engine.torrents().await?;
        for (id, tag) in pending {
            if let Some(torrent) = torrents.iter().find(|t| t.tag == tag) {
                sqlx::query(
                    "UPDATE download_task SET state = 'downloading', error = NULL, info_hash = ?, dispatching = 0,
                     dispatched_at = CURRENT_TIMESTAMP WHERE id = ? AND state = 'queued'",
                )
                .bind(torrent.hash.to_ascii_lowercase())
                .bind(id)
                .execute(self.db)
                .await?;
            } else {
                sqlx::query(
                    "UPDATE download_task SET attempts = MIN(?, MAX(0, attempts - 1)), dispatching = 0, files_planned = 0
                     WHERE id = ? AND state = 'queued'",
                )
                .bind(MAX_ATTEMPTS - 1)
                .bind(id)
                .execute(self.db)
                .await?;
            }
        }
        Ok(())
    }

    /// 种子地址与用户自己配置的来源（添加的资源站或该订阅的自定义 RSS）同主机时，允许访问局域网地址
    async fn trusted_source(&self, t: &DownloadTask, site_hosts: &[String]) -> bool {
        let host = |u: &str| url::Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase));
        let Some(target) = host(&t.torrent_url) else { return false };
        if site_hosts.contains(&target) {
            return true;
        }
        let custom: Option<(Option<String>,)> = sqlx::query_as("SELECT custom_feed_url FROM subscription WHERE id = ?")
            .bind(t.subscription_id)
            .fetch_optional(self.db)
            .await
            .ok()
            .flatten();
        custom.and_then(|(u,)| u).and_then(|u| host(&u)).as_deref() == Some(target.as_str())
    }

    async fn set_error(&self, id: i64, state: &str, msg: &str) -> AppResult<()> {
        sqlx::query("UPDATE download_task SET state = ?, error = ?, dispatching = 0 WHERE id = ?")
            .bind(state)
            .bind(msg)
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 自动下载关闭：已派发且未完成的任务暂停（保留断点）并记为策略暂停，返回本次暂停的数量。
    /// `startup` 为启动时的第一轮：断点任务以暂停状态登记，之前在做种的已完成任务照常继续做种
    pub async fn policy_pause(&self, engine: &dyn DownloadEngine, torrents: &[TorrentInfo], startup: bool) -> AppResult<usize> {
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, info_hash FROM download_task WHERE attempts > 0 AND info_hash IS NOT NULL AND completed_at IS NULL
               AND superseded = 0 AND policy_paused = 0 AND state = 'downloading'",
        )
        .fetch_all(self.db)
        .await?;
        let mut paused = 0;
        for (id, hash) in rows {
            let running = torrents
                .iter()
                .find(|t| t.hash.eq_ignore_ascii_case(&hash))
                .is_some_and(|t| !matches!(t.state, TorrentState::Paused));
            if running {
                if let Err(e) = engine.pause(&hash).await {
                    tracing::debug!(id, error = %e, "策略暂停任务失败，下轮重试");
                    continue;
                }
                paused += 1;
            }
            sqlx::query("UPDATE download_task SET policy_paused = 1 WHERE id = ?")
                .bind(id)
                .execute(self.db)
                .await?;
        }
        if startup {
            let seeding: Vec<(i64, String)> = sqlx::query_as(
                "SELECT id, info_hash FROM download_task WHERE state = 'seeding' AND completed_at IS NOT NULL AND seed_stopped = 0 AND info_hash IS NOT NULL",
            )
            .fetch_all(self.db)
            .await?;
            for (id, hash) in seeding {
                if let Err(e) = engine.resume(&hash).await {
                    tracing::debug!(id, error = %e, "继续做种失败");
                }
            }
        }
        Ok(paused)
    }

    /// 策略暂停、等待恢复的任务：(ID, info hash, 保存目录)
    pub async fn policy_paused(&self) -> AppResult<Vec<(i64, String, String)>> {
        Ok(sqlx::query_as(
            "SELECT id, info_hash, save_path FROM download_task WHERE policy_paused = 1 AND info_hash IS NOT NULL AND detached = 0
               AND completed_at IS NULL AND superseded = 0",
        )
        .fetch_all(self.db)
        .await?)
    }

    /// 不等下一次内核同步，避免紧接着的模式切换把手动暂停当成策略暂停。
    pub async fn record_manual_pause(&self, id: i64) -> AppResult<()> {
        sqlx::query("UPDATE download_task SET policy_paused=0, state=CASE WHEN completed_at IS NULL THEN 'paused' ELSE 'completed' END WHERE id=?")
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    pub async fn clear_policy_pause(&self, id: i64) -> AppResult<()> {
        sqlx::query("UPDATE download_task SET policy_paused = 0 WHERE id = ?")
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 闸门打开时，保存目录已不可用（原磁盘掉线、挂载变成占位目录）的已派发任务暂停，等原路径恢复后再继续，
    /// 不把断点改指新目录。返回暂停数量
    pub async fn pause_unavailable_paths(&self, engine: &dyn DownloadEngine) -> AppResult<usize> {
        let rows: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT id, info_hash, save_path FROM download_task WHERE attempts > 0 AND info_hash IS NOT NULL AND completed_at IS NULL
               AND superseded = 0 AND policy_paused = 0 AND state = 'downloading'",
        )
        .fetch_all(self.db)
        .await?;
        let mut paused = 0;
        for (id, hash, save_path) in rows {
            let path = PathBuf::from(&save_path);
            let ok = tokio::task::spawn_blocking(move || crate::core::policy::save_path_present(&path))
                .await
                .unwrap_or(false);
            if ok {
                continue;
            }
            if engine.pause(&hash).await.is_ok() {
                sqlx::query("UPDATE download_task SET policy_paused = 1 WHERE id = ?")
                    .bind(id)
                    .execute(self.db)
                    .await?;
                tracing::warn!(id, path = %save_path, "保存位置不可用，暂停任务");
                paused += 1;
            }
        }
        Ok(paused)
    }

    /// 同步引擎状态，返回新完成的任务 ID。
    pub async fn sync(&self, torrents: &[TorrentInfo]) -> AppResult<Vec<i64>> {
        let active: Vec<DownloadTask> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{TASK_SELECT} WHERE t.state IN ('downloading', 'paused', 'seeding', 'completed', 'error') AND t.attempts > 0 AND t.superseded = 0"
        )))
        .fetch_all(self.db)
        .await?;
        let mut completed = Vec::new();
        for t in active {
            let Some(info) = torrents
                .iter()
                .find(|x| x.tag == t.tag || t.info_hash.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(&x.hash)))
            else {
                if matches!(t.state.as_str(), "downloading" | "paused") {
                    self.set_error(t.id, "error", "任务在下载引擎中丢失，可点击重试").await?;
                    notify_failed(&t, "任务在下载引擎中丢失，可点击重试");
                }
                continue;
            };
            let state = map_state(info);
            if state == "error"
                && t.state != "error"
                && let TorrentState::Error(e) = &info.state
            {
                notify_failed(&t, e);
            }
            let done = info.finished;
            if done && t.completed_at.is_none() {
                completed.push(t.id);
            }
            sqlx::query(
                "UPDATE download_task SET state = ?, engine_queued = ?, progress = ?, size = ?, downloaded = ?, dl_speed = ?, up_speed = ?, eta = ?, info_hash = ?,
                 error = CASE WHEN ? = 'error' THEN ? ELSE NULL END,
                 completed_at = CASE WHEN ? AND completed_at IS NULL THEN CURRENT_TIMESTAMP ELSE completed_at END WHERE id = ?",
            )
            .bind(state)
            .bind(state == "downloading" && info.queued)
            .bind(info.progress.clamp(0.0, 1.0))
            .bind(info.total_size)
            .bind(info.downloaded)
            .bind(info.dl_speed)
            .bind(info.up_speed)
            .bind(info.eta.filter(|e| *e > 0 && *e < 8_640_000))
            .bind(info.hash.to_ascii_lowercase())
            .bind(state)
            .bind(match &info.state {
                TorrentState::Error(e) => Some(e.clone()),
                _ => None,
            })
            .bind(done)
            .bind(t.id)
            .execute(self.db)
            .await?;
        }
        Ok(completed)
    }

    /// 将完成的任务整理到媒体库（硬链接优先，不影响做种）。
    /// 逐文件容错：单个文件失败不影响其他文件；无法识别集数的视频（剧场版、OVA、SP）放入 `Specials`。
    /// 结果写入 `organize_error`，返回成功整理的文件数。
    pub async fn organize(&self, engine: &dyn DownloadEngine, settings: &Settings, id: i64) -> AppResult<usize> {
        let t = match self.get(id).await {
            Err(AppError::NotFound) => return Ok(0),
            result => result?,
        };
        if t.episode_pending == Some(true) {
            return Err(AppError::validation_t("episode", "confirmEpisode", &[], "请先在订阅资源中确认本季集号"));
        }
        let Some(hash) = t.info_hash.clone() else {
            return Err(AppError::Platform("任务缺少 info hash".into()));
        };
        let files = engine.files(&hash).await?;
        let title = t.anime_title.clone().unwrap_or_else(|| t.title.clone());
        let save = PathBuf::from(&t.save_path);

        let videos: Vec<_> = files.iter().filter(|f| is_video(Path::new(&f.path))).collect();
        let mut placed = 0;
        let mut replaced = 0;
        let mut errors = Vec::new();
        let plan = FilePlan::from(&t);
        let (mapped, single) = map_episodes(&plan, &title, &videos);
        let film = !single && is_single_episode_release(&plan);
        let mut seen = std::collections::HashSet::new();
        let duplicates: std::collections::HashSet<_> = mapped.iter().filter_map(|video| video.episode).filter(|ep| !seen.insert(*ep)).collect();
        if film && !videos.iter().zip(&mapped).any(|(file, video)| video.episode == Some(1) && file.progress >= 1.0) {
            errors.push("未找到已下载的剧场版正片".to_owned());
        }
        for (f, video) in videos.iter().zip(mapped) {
            if f.progress < 1.0 {
                continue;
            }
            if !single && !film && !video.extra && video.numbered && video.episode.is_none_or(|ep| duplicates.contains(&ep)) {
                errors.push(format!("{}：无法唯一确定本季集号", f.path));
                continue;
            }
            let episode = video.episode.and_then(|n| u32::try_from(n).ok());
            // 合集里媒体库已有的集（导入或扫描进来的旧文件）保留原文件，不替换：合集只用来补缺集
            if !single && self.kept_in_library(t.anime_id, episode).await? {
                continue;
            }
            match self.organize_file(&t, &title, settings, &save, f, &files, episode).await {
                Ok((was_replaced, sub_errors)) => {
                    placed += 1;
                    replaced += usize::from(was_replaced);
                    // 字幕失败不影响视频入库，但要显示出来，用户可点重试
                    errors.extend(sub_errors);
                }
                Err(e) => {
                    tracing::warn!(file = %f.path, error = %e, "整理文件失败");
                    errors.push(format!("{}：{e}", f.path));
                }
            }
        }
        let organize_error = if !videos.iter().any(|f| f.progress >= 1.0) {
            Some("下载内容中没有视频文件".to_owned())
        } else if errors.is_empty() {
            None
        } else {
            Some(format!("{} 个文件未能整理。{}", errors.len(), errors.join("；")))
        };
        self.set_organized(id, organize_error.as_deref()).await?;
        // 同一集只保留一个文件：新整理的替换旧的（v2 修正版或手动选择的其他资源），旧文件在回收站
        let note = (replaced > 0).then(|| format!("已替换媒体库中 {replaced} 个同集旧文件，旧文件已移入回收站"));
        sqlx::query("UPDATE download_task SET organize_note = ? WHERE id = ?")
            .bind(note)
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(placed)
    }

    /// 衍生作品的这一集已整理进系列 Specials 的文件
    async fn special_of(&self, anime_id: i64, episode: u32, specials: &Path) -> AppResult<Option<PathBuf>> {
        let rows: Vec<(String,)> = sqlx::query_as("SELECT path FROM media_file WHERE anime_id = ? AND episode = ? AND missing = 0 ORDER BY id DESC")
            .bind(anime_id)
            .bind(i64::from(episode))
            .fetch_all(self.db)
            .await?;
        Ok(rows.into_iter().map(|(p,)| PathBuf::from(p)).find(|p| p.parent() == Some(specials)))
    }

    /// 没有集号的单集衍生作品（剧场版等，Bangumi 集数不超过 1）此前下载整理进系列 Specials 的唯一文件：
    /// 换版本时替换它，不留两份。多集的 OVA 或已有多个无集号文件时分不清对应哪个，不替换
    async fn unnumbered_special_of(&self, anime_id: i64, specials: &Path) -> AppResult<Option<PathBuf>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT m.path FROM media_file m JOIN anime a ON a.id = m.anime_id
             WHERE m.anime_id = ? AND m.episode IS NULL AND m.source = 'download' AND m.missing = 0 AND COALESCE(a.eps, 1) <= 1",
        )
        .bind(anime_id)
        .fetch_all(self.db)
        .await?;
        let mut found = rows.into_iter().map(|(p,)| PathBuf::from(p)).filter(|p| p.parent() == Some(specials));
        Ok(match (found.next(), found.next()) {
            (Some(only), None) => Some(only),
            _ => None,
        })
    }

    /// 这一集在媒体库里已有导入或扫描进来的文件
    async fn kept_in_library(&self, anime_id: Option<i64>, episode: Option<u32>) -> AppResult<bool> {
        let (Some(anime_id), Some(episode)) = (anime_id, episode) else {
            return Ok(false);
        };
        let found: Option<(i64,)> =
            sqlx::query_as("SELECT 1 FROM media_file WHERE anime_id = ? AND episode = ? AND missing = 0 AND source IN ('scan', 'import') LIMIT 1")
                .bind(anime_id)
                .bind(i64::from(episode))
                .fetch_optional(self.db)
                .await?;
        Ok(found.is_some())
    }

    #[allow(clippy::too_many_arguments)]
    async fn organize_file(
        &self,
        t: &DownloadTask,
        title: &str,
        settings: &Settings,
        save: &Path,
        f: &super::engine::TorrentFile,
        files: &[super::engine::TorrentFile],
        episode: Option<u32>,
    ) -> AppResult<(bool, Vec<String>)> {
        let library_dir = &settings.storage.library_dir;
        let mode = settings.storage.organize_mode;
        let src = save.join(&f.path);
        let ext = ext_of(&src).unwrap_or_else(|| "mkv".into());
        // 续作放进第一季的系列目录（`Season NN`）；没有番剧信息时沿用原做法，以任务标题为目录名、第 1 季
        let folder = match &t.folder_title {
            Some(folder_title) => {
                Folder::from_row(folder_title.clone(), t.folder_year.as_deref(), t.folder_season, t.folder_offset).with_film(t.folder_film.clone())
            }
            None => Folder {
                title: title.to_owned(),
                year: None,
                season: 1,
                offset: 0,
                film: None,
            },
        };
        // 衍生作品的这一集已在系列 Specials 里（换了版本）：沿用原编号替换，不另占新编号
        // 没有集号的（剧场版）只在这次只有一个视频时替换此前唯一的那个文件
        let single_video = files.iter().filter(|x| is_video(Path::new(&x.path))).count() == 1;
        let specials = folder.show_dir(library_dir).join("Specials");
        let previous = match (folder.is_specials(), t.anime_id, episode) {
            (true, Some(anime_id), Some(ep)) => self.special_of(anime_id, ep, &specials).await?,
            (true, Some(anime_id), None) if single_video => self.unnumbered_special_of(anime_id, &specials).await?,
            _ => None,
        };
        // 剧场版正片放进与 TV 同级的「<剧名> 剧场版/<片名> (<年份>)/」；此前按旧规则放进 Specials 的同一部换掉
        let film_dst = folder.film_path(library_dir, &ext).filter(|_| episode == Some(1));
        let dst = match (&film_dst, &previous) {
            (Some(film), _) => film.clone(),
            (None, Some(old)) => old.with_extension(&ext),
            (None, None) => {
                let (lib, folder, ext, src) = (library_dir.clone(), folder.clone(), ext.clone(), src.clone());
                tokio::task::spawn_blocking(move || folder.video_path(&lib, episode, &ext, &src))
                    .await
                    .map_err(|e| AppError::Platform(e.to_string()))?
            }
        };
        // 换版本时旧版本可能是另一种封装（mp4 → mkv）或带着旧字幕：先移入回收站
        let stale = if film_dst.is_some() {
            let (d, old) = (dst.clone(), previous.clone());
            tokio::task::spawn_blocking(move || {
                let mut stale = stale_siblings(&d);
                // 旧规则命名的那一份连同它的字幕（`stale_siblings` 不含它自己）
                if let Some(o) = old.filter(|o| *o != d) {
                    for extra in stale_siblings(&o).into_iter().chain(std::iter::once(o.clone())) {
                        if extra != d && !stale.contains(&extra) && std::fs::symlink_metadata(&extra).is_ok() {
                            stale.push(extra);
                        }
                    }
                }
                stale
            })
            .await
            .unwrap_or_default()
        } else if (episode.is_some() && !folder.is_specials()) || previous.is_some() {
            let d = dst.clone();
            tokio::task::spawn_blocking(move || stale_siblings(&d)).await.unwrap_or_default()
        } else {
            Vec::new()
        };
        let (s, d) = (src.clone(), dst.clone());
        let lib = library_dir.clone();
        let placed = tokio::task::spawn_blocking(move || place(&s, &d, mode, &lib))
            .await
            .map_err(|e| AppError::Platform(e.to_string()))??;
        let mut replaced_other = false;
        for old in stale {
            replaced_other |= is_video(&old);
            let p = old.clone();
            let lib = library_dir.clone();
            match tokio::task::spawn_blocking(move || discard(&p, &lib)).await {
                // 有观看记录的旧版本保留记录，新版本入库时接上（换版本不丢「已看」）
                Ok(Ok(())) => Library { db: self.db }.forget_path(&old).await?,
                _ => tracing::warn!(file = %old.display(), "旧版本文件未能移入回收站"),
            }
        }

        // 同名外挂字幕一并整理，统一命名为 `<视频名>.<语言>.ass`（失败不影响视频本身）
        let base = &f.path[..f.path.len().saturating_sub(ext.len() + 1)];
        let mut used: Vec<PathBuf> = Vec::new();
        let mut sub_errors = Vec::new();
        for sub in files
            .iter()
            // 同目录、主名完全一致（之后只能是 `.语言` 后缀）：`Show 1.mkv` 不会配上 `Show 10.ass`
            .filter(|x| {
                is_subtitle(Path::new(&x.path))
                    && x.path.starts_with(base)
                    && x.path.is_char_boundary(base.len())
                    && x.path[base.len()..].starts_with('.')
                    && !x.path[base.len() + 1..].contains(['/', '\\'])
            })
        {
            let sub_src = save.join(&sub.path);
            let sub_ext = ext_of(Path::new(&sub.path)).unwrap_or_else(|| "ass".into());
            let lang = subtitle_lang(&sub.path[base.len()..]);
            let mut sub_dst = subtitle_path(&dst, lang, &sub_ext);
            // 同一语言有多份字幕时加序号，避免互相覆盖
            let mut n = 2;
            while used.contains(&sub_dst) {
                sub_dst = subtitle_path(&dst, Some(&format!("{}{n}", lang.map(|l| format!("{l}.")).unwrap_or_default())), &sub_ext);
                n += 1;
            }
            used.push(sub_dst.clone());
            let lib = library_dir.clone();
            match tokio::task::spawn_blocking(move || place(&sub_src, &sub_dst, mode, &lib)).await {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => {
                    tracing::warn!(file = %sub.path, error = %e, "整理字幕失败");
                    sub_errors.push(format!("字幕 {}：{e}", sub.path));
                }
                Err(e) => sub_errors.push(format!("字幕 {}：{e}", sub.path)),
            }
        }
        Library { db: self.db }
            .register(t.anime_id, title, episode.map(i64::from), &dst, f.size.max(0) as u64, "download", Some(t.id))
            .await?;
        Ok((placed == Placed::Replaced || replaced_other, sub_errors))
    }

    /// 标记已整理并记录结果；不会再自动重试，用户可在下载页点击重试。
    pub async fn set_organized(&self, id: i64, organize_error: Option<&str>) -> AppResult<()> {
        sqlx::query("UPDATE download_task SET organized = 1, organize_error = ? WHERE id = ?")
            .bind(organize_error)
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    pub async fn unorganized_completed(&self) -> AppResult<Vec<i64>> {
        let rows: Vec<(i64,)> =
            sqlx::query_as("SELECT id FROM download_task WHERE completed_at IS NOT NULL AND organized = 0 AND info_hash IS NOT NULL AND racing = 0")
                .fetch_all(self.db)
                .await?;
        Ok(rows.into_iter().map(|(i,)| i).collect())
    }

    /// 启动时重新开始监测周期：程序关闭期间不计入
    pub async fn reset_active_time(&self) -> AppResult<()> {
        sqlx::query("UPDATE download_task SET active_secs = 0, watch_progress = NULL WHERE active_secs <> 0 OR watch_progress IS NOT NULL")
            .execute(self.db)
            .await?;
        // 「等待资源」保留：重启后照样不占名额，有速度时再回到队列
        sqlx::query("UPDATE download_task SET idle_secs = 0, idle_mark = NULL WHERE idle_secs <> 0 OR idle_mark IS NOT NULL")
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 推进「等待资源」判定（`elapsed` 为距上次的秒数），返回状态有变化的任务数。
    /// 占着名额在下载的任务连续 [`PARK_AFTER_SECS`] 内下载不足 [`PARK_MAX_GAIN`] 即让出名额：移出内核自动队列，
    /// 照常连接 tracker / DHT 找资源，排在后面的任务立即开始；等待中 [`UNPARK_WINDOW_SECS`] 内下载达到 [`UNPARK_MIN_GAIN`]
    /// 且同时下载数（`slots`）有空位时回到队列最前，不挤掉正在下载的任务；没有空位时照常在后台下载。
    /// 暂停、完成、出错时清除（连同计时）；换源追加的来源本就不占名额，不参与。
    /// 只改记录，内核里的调整由 [`Downloads::unmanaged_hashes`] 每轮对齐。
    pub async fn update_parking(&self, torrents: &[TorrentInfo], slots: usize, elapsed: i64) -> AppResult<usize> {
        const LEFT: &str = "(state <> 'downloading' OR completed_at IS NOT NULL OR superseded = 1)";
        let mut changed = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE download_task SET parked = 0, idle_secs = 0, idle_mark = NULL WHERE parked = 1 AND {LEFT}"
        )))
        .execute(self.db)
        .await?
        .rows_affected() as usize;
        // 中途出错、暂停的任务计时作废，重试或继续后从头计
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE download_task SET idle_secs = 0, idle_mark = NULL WHERE (idle_secs <> 0 OR idle_mark IS NOT NULL) AND {LEFT}"
        )))
        .execute(self.db)
        .await?;
        let extra = self.extra_hashes().await?;
        // 占着名额的任务：受自动队列管理、未排队、未下完（校验中也占）
        let holding = torrents
            .iter()
            .filter(|t| t.managed && !t.queued && !t.finished && matches!(t.state, TorrentState::Downloading | TorrentState::Checking))
            .count();
        let mut free = slots.saturating_sub(holding);
        let rows: Vec<(i64, String, bool, i64, Option<i64>)> = sqlx::query_as(
            "SELECT id, info_hash, parked, idle_secs, idle_mark FROM download_task
             WHERE state = 'downloading' AND completed_at IS NULL AND superseded = 0 AND info_hash IS NOT NULL",
        )
        .fetch_all(self.db)
        .await?;
        for (id, hash, parked, secs, mark) in rows {
            let Some(t) = torrents.iter().find(|t| t.hash.eq_ignore_ascii_case(&hash)) else {
                continue;
            };
            let before = Idle { parked, secs, mark };
            let is_extra = extra.iter().any(|h| h.eq_ignore_ascii_case(&hash));
            let after = before.step(t, is_extra, free > 0, elapsed);
            if after == before {
                continue;
            }
            if after.parked != before.parked {
                changed += 1;
                if !after.parked {
                    free = free.saturating_sub(1);
                }
                tracing::info!(
                    id,
                    parked = after.parked,
                    "{}",
                    if after.parked {
                        "长时间没有进度，让出下载名额"
                    } else {
                        "已恢复下载，回到下载队列"
                    }
                );
            }
            sqlx::query("UPDATE download_task SET parked = ?, idle_secs = ?, idle_mark = ? WHERE id = ?")
                .bind(after.parked)
                .bind(after.secs)
                .bind(after.mark)
                .bind(id)
                .execute(self.db)
                .await?;
        }
        Ok(changed)
    }

    /// 不占用同时下载数的任务（info hash）：换源追加的来源与等待资源的任务
    pub async fn unmanaged_hashes(&self) -> AppResult<Vec<String>> {
        let mut hashes = self.extra_hashes().await?;
        let parked: Vec<(String,)> =
            sqlx::query_as("SELECT info_hash FROM download_task WHERE parked = 1 AND state = 'downloading' AND completed_at IS NULL AND info_hash IS NOT NULL")
                .fetch_all(self.db)
                .await?;
        for (h,) in parked {
            if !hashes.iter().any(|x| x.eq_ignore_ascii_case(&h)) {
                hashes.push(h);
            }
        }
        Ok(hashes)
    }

    /// 未完成的下载组：主任务（这一集选中的版本）及与它并行下载的来源
    async fn groups(&self) -> AppResult<Vec<SourceGroup>> {
        let primaries: Vec<DownloadTask> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{TASK_SELECT} WHERE t.racing = 0 AND t.superseded = 0 AND t.completed_at IS NULL AND t.state IN ('queued', 'downloading', 'paused')"
        )))
        .fetch_all(self.db)
        .await?;
        let mut racers: Vec<DownloadTask> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{TASK_SELECT} WHERE t.racing = 1 AND t.completed_at IS NULL AND t.replaced_by IS NOT NULL ORDER BY t.id"
        )))
        .fetch_all(self.db)
        .await?;
        Ok(primaries
            .into_iter()
            .map(|primary| {
                let (mine, rest) = racers.drain(..).partition(|r| primary.release_id.is_some() && r.race_with == Some(primary.id));
                racers = rest;
                SourceGroup { primary, racers: mine }
            })
            .collect())
    }

    /// 推进下载停滞的监测周期（`elapsed` 为距上次的秒数），返回周期 `window_secs` 已满、进度增量不足 `min_gain` 的任务。
    /// 只在任务正在下载（未暂停、未在内核队列中等待）时计时，否则重新开始；周期尚未开始（刚启动）时从现在开始。
    /// 已在并行下载的组（这一集已换过源）不再监测：每集只换一次。
    pub async fn watch(&self, elapsed: i64, window_secs: i64, min_gain: f64) -> AppResult<Vec<SourceGroup>> {
        let mut due = Vec::new();
        for g in self.groups().await? {
            if !g.racers.is_empty() {
                continue;
            }
            let t = &g.primary;
            if t.state != "downloading" || t.queued || t.watch_progress.is_none() {
                if t.active_secs != 0 || t.watch_progress != Some(t.progress) {
                    self.restart_window(&g).await?;
                }
                continue;
            }
            let secs = t.active_secs + elapsed;
            if secs < window_secs {
                sqlx::query("UPDATE download_task SET active_secs = ? WHERE id = ?")
                    .bind(secs)
                    .bind(t.id)
                    .execute(self.db)
                    .await?;
                continue;
            }
            // 手动选择、集号待确认的版本不自动换源
            if g.gain() >= min_gain || t.release_locked == Some(true) || t.episode_pending == Some(true) {
                self.restart_window(&g).await?;
                continue;
            }
            due.push(g);
        }
        Ok(due)
    }

    /// 并行下载中几乎没有进度的来源（每集只换一次之外的零进度轮换）：每个来源单独计时，
    /// 正在下载（未暂停、未在内核队列中等待）满 `window_secs` 时，本周期增量不足 [`DEAD_MIN_GAIN`]
    /// 且总进度不足 [`DEAD_MAX_PROGRESS`] 即视为无有效进度；否则重新开始该来源的周期。
    /// 每组一次只返回一个，换掉后组的构成会变，下一轮再看其他来源。
    pub async fn dead_sources(&self, elapsed: i64, window_secs: i64) -> AppResult<Vec<(SourceGroup, i64)>> {
        let mut dead = Vec::new();
        for g in self.groups().await? {
            if g.racers.is_empty() {
                continue;
            }
            let mut found = None;
            for t in g.members() {
                if t.state != "downloading" || t.queued || t.watch_progress.is_none() {
                    if t.active_secs != 0 || t.watch_progress != Some(t.progress) {
                        self.restart_member(t.id).await?;
                    }
                    continue;
                }
                let secs = t.active_secs + elapsed;
                if secs < window_secs {
                    sqlx::query("UPDATE download_task SET active_secs = ? WHERE id = ?")
                        .bind(secs)
                        .bind(t.id)
                        .execute(self.db)
                        .await?;
                    continue;
                }
                let gain = t.progress - t.watch_progress.unwrap_or(t.progress);
                if found.is_none() && gain < DEAD_MIN_GAIN && t.progress < DEAD_MAX_PROGRESS {
                    found = Some(t.id);
                } else {
                    self.restart_member(t.id).await?;
                }
            }
            if let Some(id) = found {
                dead.push((g, id));
            }
        }
        Ok(dead)
    }

    /// 订阅某一集（单集版本）尚未完成的全部下载任务，并行下载的其他来源排在主任务之前
    pub async fn episode_tasks(&self, subscription_id: i64, episode: i64) -> AppResult<Vec<DownloadTask>> {
        Ok(sqlx::query_as::<_, DownloadTask>(sqlx::AssertSqlSafe(format!(
            "{TASK_SELECT} WHERE t.subscription_id = ? AND COALESCE(r.episode, t.episode) = ? AND COALESCE(r.is_batch, 0) = 0
             AND t.completed_at IS NULL AND t.state <> 'completed' ORDER BY t.racing DESC, t.id DESC"
        )))
        .bind(subscription_id)
        .bind(episode)
        .fetch_all(self.db)
        .await?)
    }

    /// 重新开始单个来源的零进度计时
    pub async fn restart_member(&self, id: i64) -> AppResult<()> {
        sqlx::query("UPDATE download_task SET active_secs = 0, watch_progress = progress WHERE id = ?")
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 重新开始监测周期：各来源以当前进度为起点
    pub async fn restart_window(&self, g: &SourceGroup) -> AppResult<()> {
        for t in g.members() {
            sqlx::query("UPDATE download_task SET active_secs = 0, watch_progress = progress WHERE id = ?")
                .bind(t.id)
                .execute(self.db)
                .await?;
        }
        Ok(())
    }

    /// 种子始终拿不到（地址失效、下载到的不是有效种子等，派发重试用尽）、从未进入内核的任务（坏种）。
    /// 坏种无论如何都下不了，手动选择的版本也一样处理
    pub async fn undispatchable(&self) -> AppResult<Vec<DownloadTask>> {
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{TASK_SELECT} WHERE {UNDISPATCHABLE} AND t.racing = 0 AND r.status = 'selected' AND r.episode_pending = 0"
        )))
        .bind(MAX_ATTEMPTS)
        .fetch_all(self.db)
        .await?)
    }

    /// 资源已不再选用（被洗版、手动换版或忽略）却还留着的未完成任务，并行下载中输掉的来源（主任务已下完），
    /// 以及超出并行上限的来源（每集最多两个来源同时下载，多出的留下载得多的）。
    /// 正常情况下切换时已立即移除；内核不可用、应用中途退出等导致没移掉的，由下载循环据此重试，直到移除成功。
    pub async fn orphaned(&self) -> AppResult<Vec<i64>> {
        let rows: Vec<(i64,)> = sqlx::query_as(
            "SELECT t.id FROM download_task t JOIN release r ON r.id = t.release_id
             WHERE r.status = 'ignored' AND t.completed_at IS NULL AND t.superseded = 0 AND t.racing = 0
             UNION
             SELECT t.id FROM download_task t WHERE t.racing = 1 AND EXISTS (
               SELECT 1 FROM download_task n WHERE n.release_id = t.replaced_by AND n.id <> t.id AND n.completed_at IS NOT NULL)
             UNION
             SELECT id FROM (SELECT id, ROW_NUMBER() OVER (PARTITION BY replaced_by ORDER BY downloaded DESC, id) AS n
               FROM download_task WHERE racing = 1 AND completed_at IS NULL AND replaced_by IS NOT NULL) WHERE n > 1",
        )
        .fetch_all(self.db)
        .await?;
        Ok(rows.into_iter().map(|(i,)| i).collect())
    }

    pub async fn replaced_by(&self, release_id: i64) -> AppResult<Vec<i64>> {
        let rows: Vec<(i64,)> = sqlx::query_as("SELECT id FROM download_task WHERE replaced_by = ?")
            .bind(release_id)
            .fetch_all(self.db)
            .await?;
        Ok(rows.into_iter().map(|(i,)| i).collect())
    }

    /// 标记为已换源：资源改为忽略，任务保留为失败记录（不可重试）；`next` 为替代版本，同一事务里选上，
    /// 避免与自动选集交错时这一集选出两个版本
    pub async fn supersede(&self, id: i64, note: &str, next: Option<(i64, &str)>) -> AppResult<()> {
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("UPDATE release SET status = 'ignored' WHERE id = (SELECT release_id FROM download_task WHERE id = ?)")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE download_task SET superseded = 1, state = 'error', error = ?, dl_speed = 0, up_speed = 0, eta = NULL WHERE id = ?")
            .bind(note)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        select_next(&mut tx, next).await?;
        tx.commit().await?;
        Ok(())
    }

    /// 清理坏种：资源改为忽略（不再选它），任务记录直接删除（从未进入内核，没有数据可留），`next` 为替代版本，
    /// 同一事务里选上。事务内确认任务仍是那样失败的（用户可能刚点了重试），否则不动，返回 `false`
    pub async fn discard_undispatchable(&self, id: i64, next: Option<(i64, &str)>) -> AppResult<bool> {
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let still: Option<(i64,)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT t.id FROM download_task t WHERE t.id = ? AND {UNDISPATCHABLE}"
        )))
        .bind(id)
        .bind(MAX_ATTEMPTS)
        .fetch_optional(&mut *tx)
        .await?;
        if still.is_none() {
            return Ok(false);
        }
        sqlx::query("UPDATE release SET status = 'ignored' WHERE id = (SELECT release_id FROM download_task WHERE id = ?)")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM download_task WHERE id = ?").bind(id).execute(&mut *tx).await?;
        select_next(&mut tx, next).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// 旧版本把坏种保留为「已换源」记录：从未进入内核，直接删除（资源早已忽略）
    pub async fn purge_bad_records(&self) -> AppResult<u64> {
        Ok(
            sqlx::query("DELETE FROM download_task WHERE superseded = 1 AND dispatched_at IS NULL AND dispatch_fatal = 1")
                .execute(self.db)
                .await?
                .rows_affected(),
        )
    }

    /// 并行换源：选上替代版本 `next`，原任务不移除，标记为与 `next` 并行下载（先下完的留下）。
    /// 原版本资源改为忽略，这一集仍只有一个选中的版本；此前与原版本并行的任务、等待原版本入库后清理的旧任务
    /// 一并改为跟随 `next`。替代版本已被选走或忽略时不换，返回 `false`。
    pub async fn race(&self, id: i64, next: i64, reason: &str) -> AppResult<bool> {
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let Some((Some(own),)) = sqlx::query_as::<_, (Option<i64>,)>("SELECT release_id FROM download_task WHERE id = ? AND completed_at IS NULL")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(false);
        };
        let picked = sqlx::query("UPDATE release SET status = 'selected', select_reason = ? WHERE id = ? AND status = 'available'")
            .bind(reason)
            .bind(next)
            .execute(&mut *tx)
            .await?;
        if picked.rows_affected() != 1 {
            tx.rollback().await?;
            return Ok(false);
        }
        sqlx::query("UPDATE release SET status = 'ignored' WHERE id = ?")
            .bind(own)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE download_task SET replaced_by = ? WHERE replaced_by = ?")
            .bind(next)
            .bind(own)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE download_task SET racing = 1, replaced_by = ?, active_secs = 0, watch_progress = NULL WHERE (replaced_by = ? AND racing = 1) OR id = ?",
        )
        .bind(next)
        .bind(next)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// 应作为额外来源下载的任务（info hash）：同时下载的组里最早的来源占用常规下载名额，其余不占
    pub async fn extra_hashes(&self) -> AppResult<Vec<String>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "WITH m AS (
               SELECT id, info_hash, replaced_by AS g FROM download_task WHERE racing = 1 AND completed_at IS NULL AND replaced_by IS NOT NULL
               UNION ALL
               SELECT t.id, t.info_hash, t.release_id FROM download_task t WHERE t.racing = 0 AND t.superseded = 0 AND t.completed_at IS NULL
                 AND EXISTS (SELECT 1 FROM download_task r WHERE r.racing = 1 AND r.replaced_by = t.release_id AND r.completed_at IS NULL))
             SELECT info_hash FROM m WHERE info_hash IS NOT NULL AND id > (SELECT MIN(id) FROM m AS o WHERE o.g = m.g)",
        )
        .fetch_all(self.db)
        .await?;
        Ok(rows.into_iter().map(|(h,)| h).collect())
    }

    /// 任务所在下载组的全部来源：主任务在前（传入并行来源时找到它的主任务）；不在并行下载中时只有它自己
    pub async fn group_of(&self, id: i64) -> AppResult<Vec<DownloadTask>> {
        let t = self.get(id).await?;
        let primary = match t.race_with {
            Some(p) => self.get(p).await?,
            None => t,
        };
        let racers = if primary.completed_at.is_none() && !primary.racing {
            sqlx::query_as::<_, DownloadTask>(sqlx::AssertSqlSafe(format!(
                "{TASK_SELECT} WHERE t.racing = 1 AND t.completed_at IS NULL AND t.replaced_by = ? AND t.id <> ? ORDER BY t.id"
            )))
            .bind(primary.release_id)
            .bind(primary.id)
            .fetch_all(self.db)
            .await?
        } else {
            Vec::new()
        };
        let id = primary.id;
        Ok(std::iter::once(primary).chain(racers.into_iter().filter(|r| r.race_with == Some(id))).collect())
    }

    /// 并行下载中先下完的来源：主任务还没有下完时它胜出，恢复选用，主任务的版本改为忽略
    /// （未完成的任务由 [`Self::orphaned`] 立即清理）。主任务也已下完、或已改为手动选择的版本时
    /// 它作废，不再整理，返回需要移除的任务。
    pub async fn settle_races(&self) -> AppResult<Vec<i64>> {
        let done: Vec<(i64, i64, i64)> = sqlx::query_as(
            "SELECT id, release_id, replaced_by FROM download_task
             WHERE racing = 1 AND completed_at IS NOT NULL AND release_id IS NOT NULL AND replaced_by IS NOT NULL",
        )
        .fetch_all(self.db)
        .await?;
        let mut lost = Vec::new();
        for (id, own, target) in done {
            let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
            // 读出后可能已被并发修改（例如用户点了保留此版本）：在事务内确认仍是同一场并行
            if !still_racing(&mut tx, id, target).await? {
                continue;
            }
            let (target_done, target_locked): (bool, bool) = sqlx::query_as(
                "SELECT EXISTS (SELECT 1 FROM download_task WHERE release_id = ?1 AND id <> ?2 AND completed_at IS NOT NULL),
                        COALESCE((SELECT locked FROM release WHERE id = ?1), 0)",
            )
            .bind(target)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            // 同一轮里两个来源都下完时主任务胜出，避免重复整理
            if target_done || target_locked {
                sqlx::query("UPDATE download_task SET organized = 1, organize_note = '另一个来源已先下完，此来源不再整理' WHERE id = ?")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
                lost.push(id);
                continue;
            }
            sqlx::query("UPDATE release SET status = 'ignored' WHERE id = ?")
                .bind(target)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE release SET status = 'selected', select_reason = '换源期间原版本先下完' WHERE id = ?")
                .bind(own)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE download_task SET racing = 0, replaced_by = NULL WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            // 其他仍在并行的旧任务也输了：取消标记后由 orphaned 清理；等待入库后清理的旧任务改为跟随胜出的版本
            sqlx::query("UPDATE download_task SET racing = 0, replaced_by = NULL WHERE racing = 1 AND replaced_by = ? AND completed_at IS NULL")
                .bind(target)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE download_task SET replaced_by = ? WHERE replaced_by = ?")
                .bind(own)
                .bind(target)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            tracing::info!(id, release = own, from = target, "换源期间原版本先下完，保留原版本");
        }
        Ok(lost)
    }

    /// 并行中的旧任务所跟随的版本已不再选用（任务被删除、手动换版、偏好变化退回候选等）：
    /// 这一集换成了别的自动选择的单集版本就改为跟随它；改成了手动选择的版本或合集，旧任务不再保留；
    /// 这一集没有选中的版本时旧任务转正，恢复选用。
    pub async fn fix_races(&self) -> AppResult<usize> {
        let stale: Vec<(i64, i64, i64, i64, i64)> = sqlx::query_as(
            "SELECT t.id, t.release_id, t.replaced_by, r.subscription_id, r.episode FROM download_task t
             JOIN release r ON r.id = t.release_id
             LEFT JOIN release n ON n.id = t.replaced_by
             WHERE t.racing = 1 AND t.completed_at IS NULL AND t.replaced_by IS NOT NULL AND r.episode IS NOT NULL
               AND COALESCE(n.status, '') <> 'selected'",
        )
        .fetch_all(self.db)
        .await?;
        let mut changed = 0;
        for (id, own, target, sub, episode) in stale {
            let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
            if !still_racing(&mut tx, id, target).await? {
                continue;
            }
            // (版本, 是否不能跟随)：手动选择的版本、合集不跟随——合集一旦输给单集原任务会连带其他集
            let current: Option<(i64, bool)> = sqlx::query_as(
                "SELECT id, locked = 1 OR is_batch = 1 OR COALESCE(ep_to, episode) <> episode FROM release
                 WHERE subscription_id = ? AND status = 'selected' AND episode_pending = 0
                 AND episode IS NOT NULL AND episode <= ? AND COALESCE(ep_to, episode) >= ? ORDER BY 2, id LIMIT 1",
            )
            .bind(sub)
            .bind(episode)
            .bind(episode)
            .fetch_optional(&mut *tx)
            .await?;
            match current {
                Some((next, false)) => {
                    sqlx::query("UPDATE download_task SET replaced_by = ? WHERE id = ?")
                        .bind(next)
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                }
                Some((_, true)) => {
                    sqlx::query("UPDATE download_task SET racing = 0, replaced_by = NULL WHERE id = ?")
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                }
                None => {
                    sqlx::query("UPDATE release SET status = 'selected' WHERE id = ?")
                        .bind(own)
                        .execute(&mut *tx)
                        .await?;
                    sqlx::query("UPDATE download_task SET racing = 0, replaced_by = NULL, active_secs = 0, watch_progress = NULL WHERE id = ?")
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            tx.commit().await?;
            changed += 1;
        }
        Ok(changed)
    }

    /// 已提交给内核、尚未完成、还没决定要下载哪些文件的多文件任务（取得元数据后再决定）
    pub async fn unplanned(&self) -> AppResult<Vec<DownloadTask>> {
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{TASK_SELECT} WHERE t.files_planned = 0 AND t.attempts > 0 AND t.superseded = 0 AND t.completed_at IS NULL
             AND t.info_hash IS NOT NULL AND t.state IN ('downloading', 'paused')"
        )))
        .fetch_all(self.db)
        .await?)
    }

    pub async fn set_files_planned(&self, id: i64) -> AppResult<()> {
        sqlx::query("UPDATE download_task SET files_planned = 1 WHERE id = ?")
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 决定多文件任务里不需要下载的文件（返回内核文件序号）：NCOP / NCED / CM / PV 等附带视频，
    /// 以及合集里媒体库已有的集；对应的外挂字幕一并跳过。只有一个视频、或全部视频都会被跳过时不跳过任何集
    pub async fn plan_skipped_files(&self, t: &DownloadTask, files: &[super::engine::TorrentFile]) -> AppResult<Vec<i32>> {
        self.skipped_files(&FilePlan::from(t), files).await
    }

    pub(crate) async fn plan_probe(&self, release: i64, files: &[super::engine::TorrentFile], skip_unneeded: bool) -> AppResult<Vec<i32>> {
        if !skip_unneeded || files.len() <= 1 {
            return Ok(Vec::new());
        }
        let plan: FilePlan = sqlx::query_as(
            "SELECT s.anime_id, r.title, COALESCE(NULLIF(a.name_cn, ''), a.name) AS anime_title, a.name AS original_anime_title,
             s.keyword AS subscription_keyword, COALESCE(s.episode_offset, s.auto_offset) AS ep_offset, a.eps AS season_total,
             COALESCE(s.auto_offset = 0, 0) AS known_first, r.episode, r.ep_to AS release_end
             FROM release r JOIN subscription s ON s.id=r.subscription_id JOIN anime a ON a.id=s.anime_id WHERE r.id=?",
        )
        .bind(release)
        .fetch_one(self.db)
        .await?;
        self.skipped_files(&plan, files).await
    }

    async fn skipped_files(&self, t: &FilePlan, files: &[super::engine::TorrentFile]) -> AppResult<Vec<i32>> {
        let videos: Vec<_> = files.iter().filter(|f| is_video(Path::new(&f.path))).collect();
        if videos.len() <= 1 {
            return Ok(Vec::new());
        }
        let title = t.anime_title.clone().unwrap_or_else(|| t.title.clone());
        let (mapped, single) = map_episodes(t, &title, &videos);
        let mut extras = Vec::new();
        let mut owned = Vec::new();
        for (f, video) in videos.iter().zip(&mapped) {
            if video.extra {
                extras.push(*f);
            } else if !single
                && let Some(ep) = video.episode
                && self.in_library(t.anime_id, ep).await?
            {
                owned.push(*f);
            }
        }
        let mut skipped: Vec<&super::engine::TorrentFile> = extras.clone();
        // 合集里的集都已在媒体库：说明集号判断可能有误，保守起见照常下载正片
        if extras.len() + owned.len() < videos.len() {
            skipped.extend(owned);
        }
        if skipped.len() >= videos.len() {
            return Ok(Vec::new());
        }
        let mut out: Vec<i32> = skipped.iter().map(|f| f.index).collect();
        for sub in files.iter().filter(|x| is_subtitle(Path::new(&x.path))) {
            let follows = skipped.iter().any(|v| {
                let base = v.path.rsplit_once('.').map_or(v.path.as_str(), |(b, _)| b);
                sub.path.starts_with(base) && sub.path[base.len()..].starts_with('.')
            });
            if follows {
                out.push(sub.index);
            }
        }
        Ok(out)
    }

    /// 媒体库里已有这一集（任何来源，文件仍存在）
    async fn in_library(&self, anime_id: Option<i64>, episode: i64) -> AppResult<bool> {
        let Some(anime_id) = anime_id else { return Ok(false) };
        let found: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM media_file WHERE anime_id = ? AND episode = ? AND missing = 0 LIMIT 1")
            .bind(anime_id)
            .bind(episode)
            .fetch_optional(self.db)
            .await?;
        Ok(found.is_some())
    }

    /// 做种中、尚未因上限停止做种的已完成任务（info hash, 任务 ID, 是否已整理成功）
    pub async fn seeding_tasks(&self) -> AppResult<Vec<(i64, String, bool, bool)>> {
        Ok(sqlx::query_as(
            "SELECT id, info_hash, organized = 1 AND organize_error IS NULL, seed_cleanup_pending FROM download_task
             WHERE completed_at IS NOT NULL AND superseded = 0 AND info_hash IS NOT NULL AND attempts > 0
               AND ((seed_stopped = 0 AND state = 'seeding') OR
                    (seed_cleanup_pending = 1 AND organized = 1 AND organize_error IS NULL))",
        )
        .fetch_all(self.db)
        .await?)
    }

    /// 达到做种上限：记下已停止（之后用户手动继续做种不再干预）；删除了下载副本时任务改为已完成、清空速度
    pub async fn set_seed_stopped(&self, id: i64, removed: bool, cleanup_pending: bool) -> AppResult<()> {
        sqlx::query(
            "UPDATE download_task SET seed_stopped = 1, seed_cleanup_pending = ?,
             state = CASE WHEN ? THEN 'completed' ELSE state END, dl_speed = CASE WHEN ? THEN 0 ELSE dl_speed END,
             up_speed = CASE WHEN ? THEN 0 ELSE up_speed END,
             organize_note = CASE WHEN ? THEN '已达到做种上限，下载目录里的副本已删除，媒体库文件不受影响' ELSE organize_note END WHERE id = ?",
        )
        .bind(cleanup_pending)
        .bind(removed)
        .bind(removed)
        .bind(removed)
        .bind(removed)
        .bind(id)
        .execute(self.db)
        .await?;
        Ok(())
    }

    pub async fn cancel_seed_cleanup(&self, id: i64) -> AppResult<()> {
        sqlx::query("UPDATE download_task SET seed_cleanup_pending = 0 WHERE id = ? AND seed_cleanup_pending = 1")
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 内核中仍在的报错任务清错后继续下载（保留尝试次数与内核归属）
    pub async fn resume_errored(&self, id: i64) -> AppResult<()> {
        sqlx::query("UPDATE download_task SET state = 'downloading', detached=0, policy_paused=0, error = NULL WHERE id = ? AND state = 'error'")
            .bind(id)
            .execute(self.db)
            .await?;
        sqlx::query("UPDATE download_task SET organized = 0, organize_error = NULL WHERE id = ? AND organize_error IS NOT NULL")
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 重试：下载失败的任务重新排队；整理失败的任务重新整理。
    pub async fn retry(&self, id: i64) -> AppResult<()> {
        sqlx::query("UPDATE download_task SET state = 'queued', detached=0, policy_paused=0, dispatching=0, attempts = 0, error = NULL, superseded = 0, active_secs = 0, watch_progress = NULL WHERE id = ? AND state = 'error'")
            .bind(id)
            .execute(self.db)
            .await?;
        sqlx::query("UPDATE download_task SET organized = 0, organize_error = NULL WHERE id = ? AND organize_error IS NOT NULL")
            .bind(id)
            .execute(self.db)
            .await?;
        Ok(())
    }

    /// 删除任务记录；对应资源标记为忽略，避免被重新下载。
    pub async fn remove(&self, id: i64) -> AppResult<DownloadTask> {
        let t = self.get(id).await?;
        sqlx::query("UPDATE release SET status = 'ignored' WHERE id = (SELECT release_id FROM download_task WHERE id = ?)")
            .bind(id)
            .execute(self.db)
            .await?;
        sqlx::query("DELETE FROM download_task WHERE id = ?").bind(id).execute(self.db).await?;
        Ok(t)
    }
}

/// 无字幕片头片尾、广告、预告、菜单等附带视频（按路径里被分隔符隔开的独立标记判断）
pub(crate) fn is_extra_video(path: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(?:^|[\s\[\(_./\\-])(?:NC[ _.-]?(?:OP|ED)\d*[a-z]?|creditless|CM\d*|PV\d*|Menu\d*|Preview\d*|Trailer\d*|Teaser\d*|SPOT\d*|Advertisement|映像特典|特典映像|花絮)(?:$|[\s\]\)_./\\-])",
        )
        .expect("extra video regex")
    });
    RE.is_match(path)
}

fn is_torrent_extra(path: &str, parsed: &crate::providers::release_parser::ParsedRelease, names: &[String]) -> bool {
    static EXTRA_DIR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^(?:extras?|bonus|specials|featurettes|NC[ _.-]?(?:OP|ED)|creditless|CM|PV|Menu|Preview|Trailer|Teaser|SPOT|Advertisement|映像特典|特典映像|花絮)(?:[ _.-]?\d+[a-z]?)?$",
        )
        .expect("extra directory regex")
    });
    let mut components = path.rsplit(['/', '\\']);
    let basename = components.next().unwrap_or_default();
    if components.any(|part| EXTRA_DIR.is_match(part.trim()) && !names.contains(&crate::subscription::matching::normalize(part))) {
        return true;
    }
    if !is_extra_video(basename) {
        return false;
    }
    // “Menu” 等独立标记也可能是番名的一部分。只从文件名中排除本番已确认的名称。
    if let Some(title) = &parsed.title
        && parsed.episode.is_some()
        && is_extra_video(title)
        && names.contains(&crate::subscription::matching::normalize(title))
    {
        return basename
            .split_once(title)
            .is_some_and(|(before, after)| is_extra_video(before) || is_extra_video(after));
    }
    true
}

struct MappedVideo {
    episode: Option<i64>,
    numbered: bool,
    extra: bool,
}

/// 多文件任务里每个视频对应本季的哪一集（整理与选择要下载的文件共用）。
/// 单文件任务沿用资源已判定的集号；合集的编号整段只采用同一种解释，且落在资源判定的范围内
fn map_episodes(t: &FilePlan, title: &str, videos: &[&super::engine::TorrentFile]) -> (Vec<MappedVideo>, bool) {
    let parsed: Vec<_> = videos
        .iter()
        .map(|f| parse_title(&Path::new(&f.path).file_stem().unwrap_or_default().to_string_lossy()))
        .collect();
    let names = [
        title,
        t.original_anime_title.as_deref().unwrap_or_default(),
        t.subscription_keyword.as_deref().unwrap_or_default(),
    ];
    let numbering = Numbering::for_subject(t.ep_offset, t.season_total, t.known_first, &names);
    // 单文件任务沿用资源已判定的集号（订阅刷新后以资源为准）
    let selected = t.episode;
    // 合集：各文件的编号整段只采用同一种解释（都按本季编号或都按系列编号），且落在资源判定的范围内
    let pack = t.release_end.zip(selected).map(|(last, first)| EpisodeRange { first, last });
    let release = parse_title(&t.title);
    let keys: Vec<_> = names
        .iter()
        .copied()
        .chain(release.title.as_deref())
        .map(crate::subscription::matching::normalize)
        .filter(|key| !key.is_empty())
        .collect();
    let extras: Vec<_> = videos
        .iter()
        .zip(&parsed)
        .map(|(f, p)| videos.len() > 1 && is_torrent_extra(&f.path, p, &keys))
        .collect();
    let single = videos.len() == 1 || (pack.is_none() && extras.iter().filter(|&&extra| !extra).count() == 1);
    let interpretations: Vec<_> = parsed
        .iter()
        .map(|p| {
            numbering
                .interpretations(p)
                .map(|r| r.filter(|r| pack.is_none_or(|p| p.first <= r.first && r.last <= p.last)))
        })
        .collect();
    let consistent = [0, 1].map(|i| {
        parsed
            .iter()
            .zip(&interpretations)
            .zip(&extras)
            .all(|((p, r), extra)| *extra || p.numbered_range().is_none() || if p.season.is_some() { r[0].or(r[1]).is_some() } else { r[i].is_some() })
    });
    let mapped: Vec<Option<i64>> = parsed
        .iter()
        .zip(&interpretations)
        .zip(&extras)
        .map(|((p, &[relative, absolute]), extra)| {
            if *extra {
                None
            } else if single {
                selected.or_else(|| p.episode.map(i64::from))
            } else if p.season.is_some() {
                // 分割放送按整季连续编号（第 3 部分合集写 S04E25–37）：本季编号放不下时用偏移换算后的集号
                relative.or(absolute).map(|r| r.first)
            } else {
                match consistent {
                    [true, false] => relative,
                    [false, true] => absolute,
                    // 没有系列编号可换算（第一季或偏移未知）：沿用文件里的编号
                    [false, false] if numbering.offset.is_none_or(|o| o <= 0) => p.numbered_range(),
                    _ => None,
                }
                .map(|r| r.first)
            }
        })
        .collect();
    // 只有一集的番（剧场版）的整部资源里带着花絮、映像特典：最大的那个正片视频（没有编号或编号为 1）是第 1 集，其余进 Specials。
    // 带编号的特典（「映像特典 01」）不抢第 1 集
    let mut mapped = mapped;
    if !single && is_single_episode_release(t) {
        mapped.fill(None);
        let film = videos
            .iter()
            .zip(&parsed)
            .zip(&extras)
            .enumerate()
            .filter(|(_, ((_, p), extra))| !**extra && p.numbered_range().is_none_or(|r| r.first == 1 && r.last == 1))
            .max_by_key(|(_, ((f, _), _))| f.size)
            .map(|(i, _)| i);
        if let Some(i) = film {
            mapped[i] = Some(1);
        }
    }
    (
        parsed
            .into_iter()
            .zip(mapped)
            .zip(extras)
            .map(|((parsed, episode), extra)| MappedVideo {
                episode,
                numbered: parsed.numbered_range().is_some(),
                extra,
            })
            .collect(),
        single,
    )
}

#[derive(FromRow)]
struct FilePlan {
    anime_id: Option<i64>,
    title: String,
    anime_title: Option<String>,
    original_anime_title: Option<String>,
    subscription_keyword: Option<String>,
    ep_offset: Option<i64>,
    season_total: Option<i64>,
    known_first: bool,
    episode: Option<i64>,
    release_end: Option<i64>,
}

impl From<&DownloadTask> for FilePlan {
    fn from(t: &DownloadTask) -> Self {
        Self {
            anime_id: t.anime_id,
            title: t.title.clone(),
            anime_title: t.anime_title.clone(),
            original_anime_title: t.original_anime_title.clone(),
            subscription_keyword: t.subscription_keyword.clone(),
            ep_offset: t.ep_offset,
            season_total: t.season_total,
            known_first: t.known_first,
            episode: t.release_episode.or(t.episode),
            release_end: t.release_end,
        }
    }
}

fn is_single_episode_release(task: &FilePlan) -> bool {
    task.season_total == Some(1) && task.episode == Some(1) && task.release_end.is_none()
}

/// 一集正在下载的来源：主任务（这一集选中的版本）与并行下载的其他来源（每集最多两个来源同时下载）
#[derive(Debug, Clone)]
pub struct SourceGroup {
    pub primary: DownloadTask,
    pub racers: Vec<DownloadTask>,
}

impl SourceGroup {
    pub fn members(&self) -> impl Iterator<Item = &DownloadTask> {
        std::iter::once(&self.primary).chain(&self.racers)
    }

    /// 本周期的进度增量：组内最好的进度相对周期开始时的最好进度
    pub fn gain(&self) -> f64 {
        let best = |f: fn(&DownloadTask) -> f64| self.members().map(f).fold(0.0, f64::max);
        best(|t| t.progress) - best(|t| t.watch_progress.unwrap_or(t.progress))
    }
}

/// 选上替代版本（仍是候选时）
async fn select_next(tx: &mut sqlx::SqliteConnection, next: Option<(i64, &str)>) -> AppResult<()> {
    if let Some((release, reason)) = next {
        sqlx::query("UPDATE release SET status = 'selected', select_reason = ? WHERE id = ? AND status = 'available'")
            .bind(reason)
            .bind(release)
            .execute(&mut *tx)
            .await?;
    }
    Ok(())
}

/// 任务在事务内仍是与 `target` 并行下载的旧任务
async fn still_racing(tx: &mut sqlx::SqliteConnection, id: i64, target: i64) -> AppResult<bool> {
    let row: Option<(bool, Option<i64>)> = sqlx::query_as("SELECT racing, replaced_by FROM download_task WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    Ok(row == Some((true, Some(target))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database;

    fn torrent(tag: &str, state: TorrentState, progress: f64) -> TorrentInfo {
        TorrentInfo {
            hash: "ABCDEF".into(),
            name: "x".into(),
            tag: tag.into(),
            state,
            progress,
            total_size: 100,
            downloaded: (progress * 100.0) as i64,
            dl_speed: 10,
            up_speed: 0,
            eta: Some(30),
            save_path: "/d".into(),
            queued: false,
            managed: true,
            finished: progress >= 1.0,
            peers: Default::default(),
        }
    }

    #[test]
    fn maps_states() {
        assert_eq!(map_state(&torrent("", TorrentState::Downloading, 0.3)), "downloading");
        assert_eq!(map_state(&torrent("", TorrentState::Paused, 0.3)), "paused");
        assert_eq!(map_state(&torrent("", TorrentState::Seeding, 1.0)), "seeding");
        assert_eq!(map_state(&torrent("", TorrentState::Paused, 1.0)), "completed");
        assert_eq!(map_state(&torrent("", TorrentState::Error("x".into()), 0.3)), "error");
    }

    async fn setup() -> (tempfile::TempDir, SqlitePool) {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番剧')")
            .execute(&db)
            .await
            .expect("a");
        sqlx::query("INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, 'k')")
            .execute(&db)
            .await
            .expect("s");
        for (id, hash, status) in [(1, "h1", "selected"), (2, "h1", "selected"), (3, "h3", "available")] {
            sqlx::query(
                "INSERT INTO release (id, subscription_id, guid, title, torrent_url, info_hash, episode, status) VALUES (?, 1, ?, 't', 'magnet:?x', ?, ?, ?)",
            )
            .bind(id)
            .bind(format!("g{id}"))
            .bind(hash)
            .bind(id)
            .bind(status)
            .execute(&db)
            .await
            .expect("r");
        }
        (tmp, db)
    }

    #[tokio::test]
    async fn enqueue_dedups_by_hash_and_is_idempotent() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        assert_eq!(d.enqueue_selected(tmp.path()).await.expect("enqueue"), 1, "相同 hash 只入队一次");
        assert_eq!(d.enqueue_selected(tmp.path()).await.expect("again"), 0);
        let list = d.list().await.expect("list");
        assert_eq!(list[0].anime_title.as_deref(), Some("番剧"));
        assert_eq!(list[0].state, "queued");
    }

    #[tokio::test]
    async fn enqueue_orders_by_episode_ascending() {
        let (tmp, db) = setup().await;
        sqlx::query("UPDATE release SET status = 'ignored'").execute(&db).await.expect("u");
        // RSS 新集在前：资源 ID 越大集数越小
        for (id, ep) in [(10, 3), (11, 2), (12, 1)] {
            sqlx::query(
                "INSERT INTO release (id, subscription_id, guid, title, torrent_url, info_hash, episode, status) VALUES (?, 1, ?, 't', 'magnet:?x', ?, ?, 'selected')",
            )
            .bind(id)
            .bind(format!("g{id}"))
            .bind(format!("h{id}"))
            .bind(ep)
            .execute(&db)
            .await
            .expect("r");
        }
        let d = Downloads { db: &db };
        assert_eq!(d.enqueue_selected(tmp.path()).await.expect("enqueue"), 3);
        let eps: Vec<(i64,)> = sqlx::query_as("SELECT episode FROM download_task ORDER BY id").fetch_all(&db).await.expect("q");
        assert_eq!(eps, vec![(1,), (2,), (3,)], "第 1 集最先建任务、最先下载");
        let batches: i64 = sqlx::query_scalar("SELECT COUNT(DISTINCT created_at) FROM download_task")
            .fetch_one(&db)
            .await
            .expect("c");
        assert_eq!(batches, 1, "同批任务共用建立时间，跨过整秒也不会被列表拆开");
        let shown: Vec<Option<i64>> = d.list().await.expect("list").iter().map(|t| t.episode).collect();
        assert_eq!(shown, vec![Some(1), Some(2), Some(3)], "同批任务按集数升序显示");
    }

    #[tokio::test]
    async fn sync_updates_progress_and_reports_completion_once() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(tmp.path()).await.expect("enqueue");
        sqlx::query("UPDATE download_task SET state = 'downloading', attempts = 1")
            .execute(&db)
            .await
            .expect("u");

        assert!(d.sync(&[torrent("aninest-1", TorrentState::Downloading, 0.5)]).await.expect("sync").is_empty());
        let t = d.get(1).await.expect("get");
        assert_eq!((t.state.as_str(), t.progress), ("downloading", 0.5));

        assert_eq!(d.sync(&[torrent("aninest-1", TorrentState::Seeding, 1.0)]).await.expect("sync"), vec![1]);
        assert!(
            d.sync(&[torrent("aninest-1", TorrentState::Seeding, 1.0)]).await.expect("sync").is_empty(),
            "只报告一次"
        );
        assert_eq!(d.unorganized_completed().await.expect("u"), vec![1]);

        // 引擎中丢失的进行中任务标记为错误
        sqlx::query("UPDATE download_task SET state = 'downloading', completed_at = NULL")
            .execute(&db)
            .await
            .expect("u");
        d.sync(&[]).await.expect("sync");
        assert_eq!(d.get(1).await.expect("get").state, "error");
        d.retry(1).await.expect("retry");
        assert_eq!(d.get(1).await.expect("get").state, "queued");
    }

    #[tokio::test]
    async fn engine_queued_tasks_show_as_waiting_below_active_ones() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        sqlx::query("UPDATE release SET status = 'selected' WHERE id = 3")
            .execute(&db)
            .await
            .expect("u");
        d.enqueue_selected(tmp.path()).await.expect("enqueue");
        sqlx::query("UPDATE download_task SET state = 'downloading', attempts = 1")
            .execute(&db)
            .await
            .expect("u");
        // 先建的任务 1 在内核队列中等待，任务 3 正在下载
        let mut waiting = torrent("aninest-1", TorrentState::Downloading, 0.1);
        waiting.queued = true;
        let mut active = torrent("aninest-3", TorrentState::Downloading, 0.1);
        active.hash = "333".into();
        d.sync(&[waiting, active]).await.expect("sync");
        let list = d.list().await.expect("list");
        let rows: Vec<(String, String, bool)> = list.iter().map(|t| (t.title.clone(), t.state.clone(), t.queued)).collect();
        assert_eq!(
            list.iter().map(|t| t.release_id).collect::<Vec<_>>(),
            [Some(3), Some(1)],
            "正在下载的排在前面：{rows:?}"
        );
        assert!(list.iter().all(|t| t.state == "downloading"));
        assert_eq!(list.iter().map(|t| t.queued).collect::<Vec<_>>(), [false, true]);
        // 排队中的任务不计停滞：开始计时后只有正在下载的那个到期
        d.watch(0, 600, 0.2).await.expect("start");
        assert_eq!(
            d.watch(600, 600, 0.2)
                .await
                .expect("due")
                .iter()
                .map(|g| g.primary.release_id)
                .collect::<Vec<_>>(),
            [Some(3)]
        );
    }

    #[test]
    fn idle_parks_after_quiet_window_and_unparks_on_speed() {
        let mut t = torrent("", TorrentState::Downloading, 0.0);
        let mut idle = Idle {
            parked: false,
            secs: 0,
            mark: None,
        };
        // 第一轮只记起点
        idle = idle.step(&t, false, true, 2);
        assert_eq!(
            idle,
            Idle {
                parked: false,
                secs: 0,
                mark: Some(0)
            }
        );
        idle = idle.step(&t, false, true, PARK_AFTER_SECS - 1);
        assert!(!idle.parked);
        // 窗口满、几乎没有进度：让出名额，重新开始计时
        t.downloaded = PARK_MAX_GAIN - 1;
        idle = idle.step(&t, false, true, 1);
        assert_eq!(
            idle,
            Idle {
                parked: true,
                secs: 0,
                mark: Some(PARK_MAX_GAIN - 1)
            }
        );
        // 已让出名额后不受内核队列管理，照样计时；1 分钟内速度不够，继续等待
        t.managed = false;
        idle = idle.step(&t, false, true, UNPARK_WINDOW_SECS);
        assert!(idle.parked);
        // 有速度但名额已满：继续在后台下载，不挤掉正在下载的任务
        t.downloaded += UNPARK_MIN_GAIN;
        assert!(idle.step(&t, false, false, 2).parked);
        // 已下载字节变少（跳过文件、校验失败）：从当前字节重新计
        let mut shrunk = t.clone();
        shrunk.downloaded = 0;
        assert_eq!(
            idle.step(&shrunk, false, true, 2),
            Idle {
                parked: true,
                secs: 0,
                mark: Some(0)
            }
        );
        // 有速度且有空位：立即回到队列
        idle = idle.step(&t, false, true, 2);
        assert_eq!(
            idle,
            Idle {
                parked: false,
                secs: 0,
                mark: Some(t.downloaded)
            }
        );
    }

    #[test]
    fn idle_counts_only_while_holding_a_slot() {
        let mut t = torrent("", TorrentState::Downloading, 0.0);
        let start = Idle {
            parked: false,
            secs: 100,
            mark: Some(0),
        };
        // 窗口满且有进度：不让出，重新开始
        t.downloaded = PARK_MAX_GAIN;
        assert_eq!(
            start.step(&t, false, true, PARK_AFTER_SECS),
            Idle {
                parked: false,
                secs: 0,
                mark: Some(PARK_MAX_GAIN)
            }
        );
        t.downloaded = 0;
        let mut queued = t.clone();
        queued.queued = true;
        assert_eq!(
            start.step(&queued, false, true, PARK_AFTER_SECS),
            Idle {
                parked: false,
                secs: 0,
                mark: None
            },
            "排队中不计时"
        );
        let checking = torrent("", TorrentState::Checking, 0.0);
        assert_eq!(start.step(&checking, false, true, PARK_AFTER_SECS).secs, 0, "校验中不计时");
        assert_eq!(
            start.step(&t, true, true, PARK_AFTER_SECS),
            Idle {
                parked: false,
                secs: 0,
                mark: None
            },
            "换源追加的来源本就不占名额"
        );
        let parked = Idle {
            parked: true,
            secs: 10,
            mark: Some(0),
        };
        assert!(parked.step(&checking, false, true, 2).parked, "校验中保持等待资源");
        let done = torrent("", TorrentState::Downloading, 1.0);
        assert!(!parked.step(&done, false, true, 2).parked, "下完后清除");
    }

    #[tokio::test]
    async fn stalled_tasks_give_up_their_slot_and_sort_below_active_ones() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        sqlx::query("UPDATE release SET status = 'selected' WHERE id = 3")
            .execute(&db)
            .await
            .expect("u");
        d.enqueue_selected(tmp.path()).await.expect("enqueue");
        sqlx::query("UPDATE download_task SET state = 'downloading', attempts = 1")
            .execute(&db)
            .await
            .expect("u");
        // 先建的任务 1 一直没有进度，任务 3 正常下载
        let mut dead = torrent("aninest-1", TorrentState::Downloading, 0.0);
        dead.hash = "111".into();
        let mut alive = torrent("aninest-3", TorrentState::Downloading, 0.0);
        alive.hash = "333".into();
        d.sync(&[dead.clone(), alive.clone()]).await.expect("sync");
        assert_eq!(d.update_parking(&[dead.clone(), alive.clone()], 3, 2).await.expect("start"), 0);
        alive.downloaded = 50 << 20;
        let changed = d.update_parking(&[dead.clone(), alive.clone()], 3, PARK_AFTER_SECS).await.expect("park");
        assert_eq!(changed, 1);
        assert_eq!(d.unmanaged_hashes().await.expect("hashes"), ["111"]);
        let list = d.list().await.expect("list");
        assert_eq!(
            list.iter().map(|t| (t.release_id, t.parked)).collect::<Vec<_>>(),
            [(Some(3), false), (Some(1), true)],
            "等待资源的排在正在下载的后面"
        );
        // 有速度后回到队列
        dead.managed = false;
        dead.downloaded = UNPARK_MIN_GAIN;
        assert_eq!(d.update_parking(&[dead.clone(), alive.clone()], 3, 2).await.expect("unpark"), 1);
        assert!(d.unmanaged_hashes().await.expect("hashes").is_empty());
        // 暂停时清除
        d.update_parking(&[dead.clone(), alive.clone()], 3, 2).await.expect("restart");
        sqlx::query("UPDATE download_task SET parked = 1, state = 'paused' WHERE release_id = 1")
            .execute(&db)
            .await
            .expect("u");
        assert_eq!(d.update_parking(&[alive], 3, 2).await.expect("clear"), 1);
        assert!(d.list().await.expect("list").iter().all(|t| !t.parked), "暂停后不再是等待资源");
    }

    #[tokio::test]
    async fn orphaned_tasks_of_ignored_releases_are_not_dispatched() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(tmp.path()).await.expect("enqueue");
        assert!(d.orphaned().await.expect("none").is_empty());
        sqlx::query("UPDATE release SET status = 'ignored' WHERE id = 1").execute(&db).await.expect("u");
        assert_eq!(d.orphaned().await.expect("orphaned"), vec![1]);
        let http = Http::new(&crate::config::NetworkSettings::default(), db.clone()).expect("http");
        assert_eq!(d.dispatch(&FilesEngine(Vec::new()), &http, &[]).await.expect("dispatch"), 0);
    }

    #[tokio::test]
    async fn remove_ignores_release() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(tmp.path()).await.expect("enqueue");
        d.remove(1).await.expect("remove");
        let (s,): (String,) = sqlx::query_as("SELECT status FROM release WHERE id = 1").fetch_one(&db).await.expect("s");
        assert_eq!(s, "ignored");
        assert_eq!(d.enqueue_selected(tmp.path()).await.expect("again"), 1, "同 hash 的另一资源可以入队");
    }

    /// 记录调用的测试内核：验证闸门关闭时没有任何传输入口被打开
    #[derive(Default)]
    struct RecordingEngine {
        calls: std::sync::Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl DownloadEngine for RecordingEngine {
        async fn status(&self) -> super::super::engine::EngineStatus {
            super::super::engine::EngineStatus::Running { version: "test".into() }
        }
        async fn add(&self, _: TorrentSource<'_>, _: &Path, tag: &str) -> AppResult<String> {
            self.calls.lock().unwrap().push(format!("add {tag}"));
            Ok("h1".into())
        }
        async fn torrents(&self) -> AppResult<Vec<TorrentInfo>> {
            Ok(Vec::new())
        }
        async fn files(&self, _: &str) -> AppResult<Vec<super::super::engine::TorrentFile>> {
            Ok(Vec::new())
        }
        async fn pause(&self, h: &str) -> AppResult<()> {
            self.calls.lock().unwrap().push(format!("pause {h}"));
            Ok(())
        }
        async fn resume(&self, h: &str) -> AppResult<()> {
            self.calls.lock().unwrap().push(format!("resume {h}"));
            Ok(())
        }
        async fn remove(&self, h: &str, _: bool) -> AppResult<()> {
            self.calls.lock().unwrap().push(format!("remove {h}"));
            Ok(())
        }
        async fn apply_settings(&self, _: &Settings) -> AppResult<()> {
            Ok(())
        }
        async fn shutdown(&self) {}
    }

    #[tokio::test]
    async fn policy_pause_holds_unfinished_tasks_and_keeps_user_pauses_apart() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(tmp.path()).await.expect("enqueue");
        sqlx::query("UPDATE download_task SET attempts = 1, state = 'downloading', info_hash = 'h1' WHERE id = 1")
            .execute(&db)
            .await
            .expect("u");
        let engine = RecordingEngine::default();
        let running = TorrentInfo {
            hash: "h1".into(),
            ..torrent("aninest-1", TorrentState::Downloading, 0.3)
        };
        assert_eq!(d.policy_pause(&engine, std::slice::from_ref(&running), false).await.expect("pause"), 1);
        assert_eq!(engine.calls.lock().unwrap().as_slice(), ["pause h1"]);
        // 重复执行幂等：已记为策略暂停的不再处理
        assert_eq!(d.policy_pause(&engine, &[running], false).await.expect("again"), 0);
        let held = d.policy_paused().await.expect("held");
        assert_eq!(held.len(), 1);
        assert!(d.get(1).await.expect("t").policy_paused);
        // 用户手动暂停后不再随闸门打开自动恢复
        d.record_manual_pause(1).await.unwrap();
        let paused = torrent("aninest-1", TorrentState::Paused, 0.3);
        assert_eq!(d.policy_pause(&engine, &[paused], false).await.unwrap(), 0);
        assert_eq!(d.get(1).await.unwrap().state, "paused");
        assert!(d.policy_paused().await.expect("none").is_empty());
        assert!(!engine.calls.lock().unwrap().iter().any(|c| c.starts_with("add") || c.starts_with("resume")));
    }

    #[tokio::test]
    async fn detached_tasks_are_never_dispatched() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(tmp.path()).await.expect("enqueue");
        sqlx::query("UPDATE download_task SET detached = 1").execute(&db).await.expect("u");
        let http = Http::new(&crate::config::NetworkSettings::default(), db.clone()).expect("http");
        let engine = RecordingEngine::default();
        assert_eq!(d.dispatch(&engine, &http, &[]).await.expect("dispatch"), 0);
        assert!(engine.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn low_space_never_fetches_queued_torrents() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        assert_eq!(d.enqueue_selected(tmp.path()).await.unwrap(), 1);
        sqlx::query("UPDATE download_task SET size=?, torrent_url='https://example.invalid/test.torrent'")
            .bind(i64::MAX)
            .execute(&db)
            .await
            .unwrap();
        let http = Http::new(&Default::default(), db.clone()).unwrap();
        let engine = RecordingEngine::default();
        for _ in 0..2 {
            assert_eq!(d.dispatch(&engine, &http, &[]).await.unwrap(), 0);
            let task = d.get(1).await.unwrap();
            assert_eq!(task.state, "queued");
            assert_eq!(task.attempts, 0);
            assert!(task.error.unwrap().contains("磁盘空间不足"));
            assert_eq!(http.byte_requests.load(std::sync::atomic::Ordering::Relaxed), 0);
        }
    }

    #[tokio::test]
    async fn queued_tasks_require_confirmed_range_and_current_policy() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        sqlx::raw_sql("UPDATE subscription SET range_confirmed=0; UPDATE anime SET eps=100;")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(d.enqueue_selected(tmp.path()).await.unwrap(), 0);
        // 从账号同步来、还没确认的番不自动入队
        sqlx::query("UPDATE subscription SET range_confirmed=1, download_hold=1")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(d.enqueue_selected(tmp.path()).await.unwrap(), 0);
        sqlx::query("UPDATE subscription SET download_hold=0").execute(&db).await.unwrap();
        assert_eq!(d.enqueue_selected(tmp.path()).await.unwrap(), 1);
        let http = Http::new(&Default::default(), db.clone()).unwrap();
        let engine = RecordingEngine::default();
        let gate = crate::core::policy::Gate::default();
        gate.update(&Settings::default(), crate::core::policy::StorageStatus { ready: true, issues: vec![] });
        assert!(gate.open());
        assert_eq!(d.dispatch_guarded(&engine, &http, &[], Some((&gate, 0))).await.unwrap(), 0);
        assert_eq!(d.get(1).await.unwrap().attempts, 0);
    }

    #[cfg(aninest_lt)]
    #[tokio::test]
    async fn online_hash_defers_dispatch_even_without_feed_hash() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(tmp.path()).await.unwrap();
        let hash = "ab".repeat(20);
        sqlx::query("UPDATE download_task SET info_hash=NULL,torrent_url=?")
            .bind(format!("magnet:?xt=urn:btih:{hash}"))
            .execute(&db)
            .await
            .unwrap();
        let http = Http::new(&Default::default(), db.clone()).unwrap();
        let engine = RecordingEngine::default();
        crate::online::mark_in_use(&hash, true);
        let pending = d.dispatch(&engine, &http, &[]).await;
        crate::online::mark_in_use(&hash, false);
        assert_eq!(pending.unwrap(), 0);
        assert_eq!(d.get(1).await.unwrap().attempts, 0);
        assert_eq!(d.dispatch(&engine, &http, &[]).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn explicit_retry_reattaches_task() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(tmp.path()).await.unwrap();
        sqlx::query("UPDATE download_task SET detached=1,state='error',attempts=1")
            .execute(&db)
            .await
            .unwrap();
        d.retry(1).await.unwrap();
        let http = Http::new(&crate::config::NetworkSettings::default(), db.clone()).unwrap();
        let engine = RecordingEngine::default();
        let n = d.dispatch(&engine, &http, &[]).await.unwrap();

        assert_eq!(n, 1);
    }
    /// 只实现 files() 的测试内核
    struct FilesEngine(Vec<super::super::engine::TorrentFile>);

    #[async_trait::async_trait]
    impl DownloadEngine for FilesEngine {
        async fn status(&self) -> super::super::engine::EngineStatus {
            super::super::engine::EngineStatus::Running { version: "test".into() }
        }
        async fn add(&self, _: TorrentSource<'_>, _: &Path, _: &str) -> AppResult<String> {
            unimplemented!()
        }
        async fn torrents(&self) -> AppResult<Vec<TorrentInfo>> {
            Ok(Vec::new())
        }
        async fn files(&self, _: &str) -> AppResult<Vec<super::super::engine::TorrentFile>> {
            Ok(self.0.clone())
        }
        async fn pause(&self, _: &str) -> AppResult<()> {
            Ok(())
        }
        async fn resume(&self, _: &str) -> AppResult<()> {
            Ok(())
        }
        async fn remove(&self, _: &str, _: bool) -> AppResult<()> {
            Ok(())
        }
        async fn apply_settings(&self, _: &Settings) -> AppResult<()> {
            Ok(())
        }
        async fn shutdown(&self) {}
    }

    /// 派发时内核 add 的结果由测试指定
    struct AddEngine(std::sync::Mutex<Option<AppResult<String>>>);

    #[async_trait::async_trait]
    impl DownloadEngine for AddEngine {
        async fn status(&self) -> super::super::engine::EngineStatus {
            super::super::engine::EngineStatus::Running { version: "test".into() }
        }
        async fn add(&self, _: TorrentSource<'_>, _: &Path, _: &str) -> AppResult<String> {
            self.0.lock().expect("lock").take().expect("add 只调用一次")
        }
        async fn torrents(&self) -> AppResult<Vec<TorrentInfo>> {
            Ok(Vec::new())
        }
        async fn files(&self, _: &str) -> AppResult<Vec<super::super::engine::TorrentFile>> {
            Ok(Vec::new())
        }
        async fn pause(&self, _: &str) -> AppResult<()> {
            Ok(())
        }
        async fn resume(&self, _: &str) -> AppResult<()> {
            Ok(())
        }
        async fn remove(&self, _: &str, _: bool) -> AppResult<()> {
            Ok(())
        }
        async fn apply_settings(&self, _: &Settings) -> AppResult<()> {
            Ok(())
        }
        async fn shutdown(&self) {}
    }

    /// 派发失败只有确定性错误（校验错误：4xx、无效种子）记为 `dispatch_fatal`；与另一任务同种子时清掉标记并给资源记下种子
    #[tokio::test]
    async fn dispatch_marks_fatal_failures_and_records_duplicate_hash() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        let http = Http::new(&Default::default(), db.clone()).expect("http");
        d.enqueue_selected(&tmp.path().join("dl")).await.expect("enqueue");
        let fatal = || async {
            let (f,): (bool,) = sqlx::query_as("SELECT dispatch_fatal FROM download_task WHERE id = 1")
                .fetch_one(&db)
                .await
                .expect("f");
            f
        };
        let requeue = || sqlx::query("UPDATE download_task SET state = 'queued', attempts = 0 WHERE id = 1").execute(&db);
        let run = |r: AppResult<String>| {
            let engine = AddEngine(std::sync::Mutex::new(Some(r)));
            let (d, http) = (&d, &http);
            async move { d.dispatch(&engine, http, &[]).await.expect("dispatch") }
        };

        run(Err(AppError::validation("torrent", "下载到的不是有效的种子文件"))).await;
        assert!(fatal().await, "确定性失败");
        requeue().await.expect("u");
        run(Err(AppError::Network("断网".into()))).await;
        assert!(!fatal().await, "网络故障不算");

        // 资源没带种子：派发后发现与另一条任务同种子
        sqlx::raw_sql(
            "UPDATE download_task SET state = 'queued', attempts = 0, dispatch_fatal = 1, info_hash = NULL WHERE id = 1;
             UPDATE release SET info_hash = NULL WHERE id = 1;
             INSERT INTO download_task (release_id, subscription_id, title, torrent_url, info_hash, tag, save_path) VALUES (3, 1, 't', 'x', 'dup', 'aninest-3', '/d')",
        )
        .execute(&db)
        .await
        .expect("u");
        assert_eq!(run(Ok("DUP".into())).await, 0);
        assert!(!fatal().await, "同种子不是坏种");
        let (error, hash): (Option<String>, Option<String>) =
            sqlx::query_as("SELECT t.error, r.info_hash FROM download_task t JOIN release r ON r.id = t.release_id WHERE t.id = 1")
                .fetch_one(&db)
                .await
                .expect("row");
        assert_eq!(error.as_deref(), Some(DUPLICATE_TORRENT));
        assert_eq!(hash.as_deref(), Some("dup"));
    }

    #[tokio::test]
    async fn organize_skips_task_removed_during_unsubscribe() {
        use super::super::engine::TorrentFile;
        let (tmp, db) = setup().await;
        let downloads = Downloads { db: &db };
        let library = Library { db: &db };
        let save = tmp.path().join("dl");
        downloads.enqueue_selected(&save).await.expect("enqueue");
        let save = save.join("aninest-1");
        std::fs::create_dir_all(&save).expect("mkdir");
        let source = save.join("某番 - 01.mkv");
        std::fs::write(&source, b"ep1").expect("write");
        let engine = FilesEngine(vec![TorrentFile::new("某番 - 01.mkv", 3, 1.0)]);
        let mut settings = Settings::default();
        settings.storage.library_dir = tmp.path().join("lib");
        assert_eq!(downloads.organize(&engine, &settings, 1).await.expect("organize"), 1);
        sqlx::query("UPDATE download_task SET organized = 0, completed_at = CURRENT_TIMESTAMP WHERE id = 1")
            .execute(&db)
            .await
            .expect("retry");
        let pending = downloads.unorganized_completed().await.expect("pending");
        assert_eq!(pending, vec![1]);

        // 下载循环取到待整理任务后，取消追番先完成清理。保留源文件来验证旧任务不会重新入库。
        downloads.remove(1).await.expect("remove");
        assert_eq!(library.delete_anime(1, &settings.storage.library_dir).await.expect("delete anime"), 1);
        crate::subscription::service::SubscriptionService::new(&db)
            .unsubscribe(1)
            .await
            .expect("unsubscribe");
        assert!(source.exists());
        assert_eq!(downloads.organize(&engine, &settings, pending[0]).await.expect("skip"), 0);
        assert_eq!(std::fs::read_dir(&settings.storage.library_dir).expect("library").count(), 0);
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_file").fetch_one(&db).await.expect("media");
        assert_eq!(rows, 0);
    }

    #[tokio::test]
    async fn organize_pack_preserves_numbering_when_only_one_episode_was_downloaded() {
        use super::super::engine::TorrentFile;
        let (tmp, db) = setup().await;
        let downloads = Downloads { db: &db };
        let download_dir = tmp.path().join("downloads");
        let save = download_dir.join("aninest-1");
        std::fs::create_dir_all(&save).unwrap();
        downloads.enqueue_selected(&download_dir).await.unwrap();
        sqlx::raw_sql(
            "UPDATE anime SET eps=3 WHERE id=1;
            UPDATE release SET episode=1, ep_to=3, is_batch=1 WHERE id=1;",
        )
        .execute(&db)
        .await
        .unwrap();
        let mut settings = Settings::default();
        settings.storage.library_dir = tmp.path().join("library");
        let library = Library { db: &db };
        for ep in [1, 2] {
            let path = settings.storage.library_dir.join(format!("imported-{ep}.mkv"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"imported").unwrap();
            library.register(Some(1), "番剧", Some(ep), &path, 8, "import", None).await.unwrap();
        }
        let mut files: Vec<_> = (1..=3)
            .map(|ep| {
                let name = format!("[G] Show - {ep:02} [1080p].mkv");
                if ep == 3 {
                    std::fs::write(save.join(&name), b"episode 3").unwrap();
                }
                let mut item = TorrentFile::new(name, 9, if ep == 3 { 1.0 } else { 0.0 });
                item.index = ep - 1;
                item
            })
            .collect();
        let mut preview = TorrentFile::new("Preview/[G] Show - 03 [1080p].mkv", 5, 0.0);
        preview.index = 3;
        preview.wanted = false;
        files.push(preview);
        let task = downloads.get(1).await.unwrap();
        let skipped = downloads.plan_skipped_files(&task, &files).await.unwrap();
        assert_eq!(skipped, [3, 0, 1], "{skipped:?}");
        let engine = FilesEngine(std::mem::take(&mut files));
        let n = downloads.organize(&engine, &settings, 1).await.unwrap();
        let rows = library.files_of(Some(1), "").await.unwrap();
        let episodes: Vec<_> = rows.iter().map(|r| r.episode).collect();
        let new = rows.iter().find(|r| r.source == "download").unwrap();
        let contents = std::fs::read_to_string(&new.path).unwrap();
        assert_eq!(n, 1);
        assert_eq!(episodes, [Some(1), Some(2), Some(3)]);
        assert_eq!(new.episode, Some(3));
        assert_eq!(contents, "episode 3");
    }

    #[tokio::test]
    async fn organize_places_specials_and_tolerates_failed_files() {
        use super::super::engine::TorrentFile;
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        let save = tmp.path().join("dl");
        d.enqueue_selected(&save).await.expect("enqueue");
        let save = save.join("aninest-1");
        sqlx::query("UPDATE download_task SET info_hash = 'abc', episode = NULL, state = 'seeding', completed_at = CURRENT_TIMESTAMP, attempts = 1")
            .execute(&db)
            .await
            .expect("u");
        std::fs::create_dir_all(save.join("pack")).expect("mkdir");
        std::fs::write(save.join("pack/[G] 某番 - 01 [1080p].mkv"), b"ep1").expect("w");
        std::fs::write(save.join("pack/[G] 某番 - 01 [1080p].ass"), b"sub").expect("w");
        std::fs::write(save.join("pack/[G] 某番 剧场版 [1080p].mkv"), b"movie").expect("w");
        let file = |p: &str, size: i64| TorrentFile::new(p, size, 1.0);
        let engine = FilesEngine(vec![
            file("pack/[G] 某番 - 01 [1080p].mkv", 3),
            file("pack/[G] 某番 - 01 [1080p].ass", 3),
            file("pack/[G] 某番 剧场版 [1080p].mkv", 5),
            // 引擎报告完成但磁盘上不存在：该文件失败，不影响其他文件
            file("pack/[G] 某番 - 02 [1080p].mkv", 3),
        ]);
        let mut settings = Settings::default();
        settings.storage.library_dir = tmp.path().join("lib");

        assert_eq!(d.organize(&engine, &settings, 1).await.expect("organize"), 2);
        let show = settings.storage.library_dir.join("番剧");
        assert_eq!(std::fs::read(show.join("Season 01/番剧 - S01E01.mkv")).expect("ep"), b"ep1");
        assert_eq!(std::fs::read(show.join("Season 01/番剧 - S01E01.ass")).expect("sub"), b"sub");
        assert_eq!(std::fs::read(show.join("Specials/番剧 - S00E01.mkv")).expect("special"), b"movie");

        let t = d.get(1).await.expect("get");
        assert!(t.organized);
        assert!(
            t.organize_error.as_deref().is_some_and(|e| e.starts_with("1 个文件未能整理")),
            "{:?}",
            t.organize_error
        );
        // 下载状态同步不会清掉整理结果
        d.sync(&[torrent("aninest-1", TorrentState::Seeding, 1.0)]).await.expect("sync");
        assert!(d.get(1).await.expect("get").organize_error.is_some());
        // 重试后重新进入待整理
        d.retry(1).await.expect("retry");
        assert_eq!(d.unorganized_completed().await.expect("u"), vec![1]);
    }

    #[tokio::test]
    async fn organize_places_sequels_in_series_folder() {
        use super::super::engine::TorrentFile;
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        let save = tmp.path().join("dl");
        d.enqueue_selected(&save).await.expect("enqueue");
        let save = save.join("aninest-1");
        sqlx::raw_sql(
            "UPDATE anime SET name_cn = '番剧 第二季', air_date = '2026-01-05';
             INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season) VALUES (1, 9, 'n', '番剧', '2023-04-01', 2);
             UPDATE download_task SET info_hash = 'abc', episode = 1, state = 'seeding', completed_at = CURRENT_TIMESTAMP, attempts = 1",
        )
        .execute(&db)
        .await
        .expect("u");
        std::fs::create_dir_all(&save).expect("mkdir");
        std::fs::write(save.join("[G] 番剧 第二季 - 01 [1080p].mkv"), b"ep").expect("w");
        let engine = FilesEngine(vec![TorrentFile::new("[G] 番剧 第二季 - 01 [1080p].mkv", 3, 1.0)]);
        let mut settings = Settings::default();
        settings.storage.library_dir = tmp.path().join("lib");

        assert_eq!(d.organize(&engine, &settings, 1).await.expect("organize"), 1);
        // 集号以资源判定的为准（第 1 集）；目录与文件名取第一季的名称与年份，不带季数
        let ep = settings.storage.library_dir.join("番剧 (2023)/Season 02/番剧 - S02E01.mkv");
        assert_eq!(std::fs::read(ep).expect("ep"), b"ep");

        // 衍生作品（季数 0）放进系列 Specials；换了版本再整理时替换原编号的文件，不另占新编号
        sqlx::query("UPDATE anime_series SET season = 0").execute(&db).await.expect("u");
        let specials = settings.storage.library_dir.join("番剧 (2023)/Specials");
        for body in [b"v1".as_slice(), b"v2".as_slice()] {
            std::fs::write(save.join("[G] 番剧 第二季 - 01 [1080p].mkv"), body).expect("w");
            sqlx::query("UPDATE download_task SET organized = 0").execute(&db).await.expect("u");
            assert_eq!(d.organize(&engine, &settings, 1).await.expect("organize"), 1);
        }
        let names: Vec<_> = std::fs::read_dir(&specials).expect("dir").map(|e| e.expect("e").file_name()).collect();
        assert_eq!(names, ["番剧 - S00E01.mkv"]);
        assert_eq!(std::fs::read(specials.join("番剧 - S00E01.mkv")).expect("sp"), b"v2");
    }

    #[tokio::test]
    async fn organize_replaces_single_episode_with_preview_and_keeps_numbered_film_main() {
        use super::super::engine::TorrentFile;
        let (tmp, db) = setup().await;
        let downloads = Downloads { db: &db };
        let save = tmp.path().join("dl");
        downloads.enqueue_selected(&save).await.unwrap();
        let save = save.join("aninest-1");
        std::fs::create_dir_all(&save).unwrap();
        sqlx::raw_sql("UPDATE release SET episode = 1; UPDATE download_task SET info_hash = 'abc', episode = 1;")
            .execute(&db)
            .await
            .unwrap();
        let mut settings = Settings::default();
        settings.storage.library_dir = tmp.path().join("lib");
        std::fs::create_dir_all(&settings.storage.library_dir).unwrap();
        let library = Library { db: &db };
        let old = settings.storage.library_dir.join("old.mkv");
        std::fs::write(&old, b"old").unwrap();
        library.register(Some(1), "番剧", Some(1), &old, 3, "scan", None).await.unwrap();
        let name = "[G] 番剧 - 02 [1080p].mkv";
        std::fs::write(save.join(name), b"new").unwrap();
        let mut preview = TorrentFile::new("Preview/番剧 - 01.mkv", 2, 0.0);
        preview.wanted = false;
        let engine = FilesEngine(vec![TorrentFile::new(name, 3, 1.0), preview]);
        assert_eq!(downloads.organize(&engine, &settings, 1).await.unwrap(), 1);
        assert!(downloads.get(1).await.unwrap().organize_error.is_none());

        sqlx::raw_sql(
            "UPDATE anime SET eps = 1 WHERE id = 1;
             INSERT INTO anime_series (anime_id, root_id, season, film_title) VALUES (1, 1, 0, '番剧 电影 (2026)');",
        )
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(downloads.organize(&engine, &settings, 1).await.unwrap(), 1);
        assert!(downloads.get(1).await.unwrap().organize_error.is_none());
        let fields = library.files_of(Some(1), "").await.unwrap();
        assert!(fields.iter().any(|file| file.episode == Some(1) && file.path.ends_with("番剧 电影 (2026).mkv")));
    }

    #[tokio::test]
    async fn organize_replaces_unnumbered_movie_in_specials() {
        use super::super::engine::TorrentFile;
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        let save = tmp.path().join("dl");
        d.enqueue_selected(&save).await.expect("enqueue");
        let save = save.join("aninest-1");
        sqlx::raw_sql(
            "UPDATE anime SET name_cn = '番剧 剧场版', air_date = '2026-01-05', eps = 1;
             INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season) VALUES (1, 9, 'n', '番剧', '2023-04-01', 0);
             UPDATE release SET episode = NULL, title = '[G] 番剧 剧场版 [1080p]' WHERE id = 1;
             UPDATE download_task SET info_hash = 'abc', episode = NULL, title = '[G] 番剧 剧场版 [1080p]', state = 'seeding', completed_at = CURRENT_TIMESTAMP, attempts = 1",
        )
        .execute(&db)
        .await
        .expect("u");
        std::fs::create_dir_all(&save).expect("mkdir");
        let mut settings = Settings::default();
        settings.storage.library_dir = tmp.path().join("lib");
        let specials = settings.storage.library_dir.join("番剧 (2023)/Specials");
        // 换了版本（文件名、封装都不同）再整理：替换原来的文件，不另占新编号
        for (name, body) in [
            ("[G] 番剧 剧场版 [1080p].mp4", b"v1".as_slice()),
            ("[H] 番剧 剧场版 [1080p].mkv", b"v2".as_slice()),
        ] {
            std::fs::write(save.join(name), body).expect("w");
            let engine = FilesEngine(vec![TorrentFile::new(name, 2, 1.0)]);
            sqlx::query("UPDATE download_task SET organized = 0").execute(&db).await.expect("u");
            assert_eq!(d.organize(&engine, &settings, 1).await.expect("organize"), 1);
        }
        let names: Vec<_> = std::fs::read_dir(&specials).expect("dir").map(|e| e.expect("e").file_name()).collect();
        assert_eq!(names, ["番剧 - S00E01.mkv"]);
        assert_eq!(std::fs::read(specials.join("番剧 - S00E01.mkv")).expect("sp"), b"v2");

        // 多集的 OVA 分不清对应哪个文件，不替换
        sqlx::query("UPDATE anime SET eps = 2").execute(&db).await.expect("u");
        let name = "[I] 番剧 剧场版 [1080p].mkv";
        std::fs::write(save.join(name), b"v3").expect("w");
        let engine = FilesEngine(vec![TorrentFile::new(name, 2, 1.0)]);
        sqlx::query("UPDATE download_task SET organized = 0").execute(&db).await.expect("u");
        assert_eq!(d.organize(&engine, &settings, 1).await.expect("organize"), 1);
        assert_eq!(std::fs::read_dir(&specials).expect("dir").count(), 2);
    }

    #[tokio::test]
    async fn organize_blocks_ambiguous_tasks_and_maps_a_pack_as_one_range() {
        use super::super::engine::TorrentFile;
        let (tmp, db) = setup().await;
        let downloads = Downloads { db: &db };
        let download_dir = tmp.path().join("downloads");
        let save = download_dir.join("aninest-1");
        downloads.enqueue_selected(&download_dir).await.unwrap();
        sqlx::raw_sql(
            "UPDATE anime SET name_cn='Show Season 2', eps=13;
            UPDATE subscription SET auto_offset=12, offset_source='chain';
            UPDATE release SET episode_pending=1, title='[G] Show [13]', episode=13, alternate_episode=1 WHERE id=1;
            UPDATE download_task SET title='[G] Show [13]', episode=13 WHERE id=1",
        )
        .execute(&db)
        .await
        .unwrap();
        std::fs::create_dir_all(&save).unwrap();
        for name in ["[G] Show [13].mkv", "[G] Show [14].mkv"] {
            std::fs::write(save.join(name), b"video").unwrap();
        }
        let engine = FilesEngine([13, 14].into_iter().map(|n| TorrentFile::new(format!("[G] Show [{n}].mkv"), 5, 1.0)).collect());
        let mut settings = Settings::default();
        settings.storage.library_dir = tmp.path().join("library");
        assert!(downloads.organize(&engine, &settings, 1).await.is_err());
        assert!(!settings.storage.library_dir.exists());

        sqlx::raw_sql(
            "UPDATE release SET episode_pending=0, episode=1, ep_to=2, is_batch=1, title='[G] Show [13–14]' WHERE id=1;
            UPDATE download_task SET title='[G] Show [13–14]' WHERE id=1",
        )
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(downloads.organize(&engine, &settings, 1).await.unwrap(), 2);
        let episodes: Vec<i64> = sqlx::query_scalar("SELECT episode FROM media_file ORDER BY episode")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(episodes, [1, 2]);
    }

    #[tokio::test]
    async fn pack_keeps_imported_episodes_and_fills_the_rest() {
        use super::super::engine::TorrentFile;
        let (tmp, db) = setup().await;
        let downloads = Downloads { db: &db };
        let download_dir = tmp.path().join("downloads");
        let save = download_dir.join("aninest-1");
        downloads.enqueue_selected(&download_dir).await.unwrap();
        sqlx::raw_sql(
            "UPDATE release SET episode=1, ep_to=2, is_batch=1, title='[G] Show [01-02]' WHERE id=1;
            UPDATE download_task SET title='[G] Show [01-02]', episode=NULL WHERE id=1;
            INSERT INTO media_file (anime_id, title, episode, path, size, source)
                SELECT anime_id, 't', 1, '/old/1.mkv', 3, 'import' FROM download_task WHERE id=1",
        )
        .execute(&db)
        .await
        .unwrap();
        std::fs::create_dir_all(&save).unwrap();
        for name in ["[G] Show [01].mkv", "[G] Show [02].mkv"] {
            std::fs::write(save.join(name), b"video").unwrap();
        }
        let engine = FilesEngine(
            ["01", "02"]
                .into_iter()
                .map(|n| TorrentFile::new(format!("[G] Show [{n}].mkv"), 5, 1.0))
                .collect(),
        );
        let mut settings = Settings::default();
        settings.storage.library_dir = tmp.path().join("library");
        assert_eq!(downloads.organize(&engine, &settings, 1).await.unwrap(), 1);
        let rows: Vec<(i64, String)> = sqlx::query_as("SELECT episode, source FROM media_file ORDER BY episode")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(rows, [(1, "import".to_owned()), (2, "download".to_owned())]);
    }

    #[tokio::test]
    async fn pack_with_season_continuous_numbering_maps_by_offset() {
        use super::super::engine::TorrentFile;
        let (tmp, db) = setup().await;
        let downloads = Downloads { db: &db };
        let download_dir = tmp.path().join("downloads");
        let save = download_dir.join("aninest-1");
        downloads.enqueue_selected(&download_dir).await.unwrap();
        // 第 3 部分（13 集，前两部分共 24 集）的合集，文件按整季连续编号 S04E25–S04E27
        sqlx::raw_sql(
            "UPDATE anime SET eps=13, name='Dr.STONE SCIENCE FUTURE 第3クール', name_cn='石纪元 科学与未来 第3部分' WHERE id=1;
            UPDATE subscription SET auto_offset=24 WHERE id=1;
            UPDATE release SET episode=1, ep_to=13, is_batch=1, title='Dr STONE S04 | 25-37' WHERE id=1;
            UPDATE download_task SET title='Dr STONE S04 | 25-37', episode=1 WHERE id=1;",
        )
        .execute(&db)
        .await
        .unwrap();
        let names: Vec<String> = (25..=27).map(|n| format!("Dr STONE 2025 S04E{n}-[1080p][BDRIP][AV1.OPUS].mkv")).collect();
        std::fs::create_dir_all(&save).unwrap();
        for name in &names {
            std::fs::write(save.join(name), b"video").unwrap();
        }
        let engine = FilesEngine(names.iter().map(|n| TorrentFile::new(n.clone(), 5, 1.0)).collect());
        let mut settings = Settings::default();
        settings.storage.library_dir = tmp.path().join("library");
        assert_eq!(downloads.organize(&engine, &settings, 1).await.unwrap(), 3);
        let episodes: Vec<i64> = sqlx::query_scalar("SELECT episode FROM media_file ORDER BY episode")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(episodes, [1, 2, 3]);
    }

    #[tokio::test]
    async fn film_with_extras_maps_largest_video_to_episode_one() {
        use super::super::engine::TorrentFile;
        let (tmp, db) = setup().await;
        let downloads = Downloads { db: &db };
        let download_dir = tmp.path().join("downloads");
        let save = download_dir.join("aninest-1");
        downloads.enqueue_selected(&download_dir).await.unwrap();
        sqlx::raw_sql(
            "UPDATE anime SET eps=1 WHERE id=1;
            UPDATE release SET episode=1, ep_to=NULL, is_batch=0, title='[G] 某剧场版 [BDRip][Fin]' WHERE id=1;
            UPDATE download_task SET title='[G] 某剧场版 [BDRip][Fin]', episode=1 WHERE id=1;",
        )
        .execute(&db)
        .await
        .unwrap();
        let files = [
            ("某剧场版/[G] 某剧场版 [1080p].mkv", 900),
            ("某剧场版/SPs/[G] 某剧场版 映像特典 [1080p].mkv", 100),
            ("某剧场版/CDs/[G] 某剧场版 [NCED].mkv", 50),
            // 带编号、没被认作特典的小文件：不抢第 1 集
            ("某剧场版/[G] 某剧场版 - 01 [480p].mkv", 200),
        ];
        for (name, _) in files {
            std::fs::create_dir_all(save.join(name).parent().unwrap()).unwrap();
            std::fs::write(save.join(name), name).unwrap();
        }
        let engine = FilesEngine(files.iter().map(|(n, size)| TorrentFile::new(n.to_string(), *size, 1.0)).collect());
        let mut settings = Settings::default();
        settings.storage.library_dir = tmp.path().join("library");
        downloads.organize(&engine, &settings, 1).await.unwrap();
        assert!(downloads.get(1).await.unwrap().organize_error.is_none());
        let rows: Vec<(Option<i64>, String)> = sqlx::query_as("SELECT episode, path FROM media_file ORDER BY episode IS NULL, path")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(rows.iter().filter(|(e, _)| *e == Some(1)).count(), 1, "{rows:?}");
        assert!(rows[0].1.contains("E01"), "{rows:?}");
        assert_eq!(std::fs::read_to_string(&rows[0].1).unwrap(), files[0].0, "最大的正片是第 1 集");
    }

    #[test]
    fn detects_extra_videos() {
        for p in [
            "[G] Show [NCOP].mkv",
            "[G] Show NCED2.mkv",
            "Show/SPs/[G] Show [NC OP1].mkv",
            "[G] Show [CM01].mkv",
            "[G] Show - PV.mp4",
            "[G] Show [Menu02].mkv",
            "Show/Extras/Creditless ED.mkv",
            "[G] Show [Preview 03].mkv",
        ] {
            assert!(is_extra_video(p), "{p}");
        }
        for p in [
            "[G] Show - 01 [1080p].mkv",
            "[G] Show [12v2].mkv",
            "[G] Commander - 03.mkv",
            "[G] PVZ - 01.mkv",
            "[G] Show SP01.mkv",
        ] {
            assert!(!is_extra_video(p), "{p}");
        }
        let names = vec!["menushow".to_owned()];
        for p in [
            "Menu Show [01-02]/[G] Menu Show - 01 [1080p].mkv",
            "Menu Show [01-02]/[G] Menu Show - 02 [1080p].mkv",
            "Menu.Show.S01.1080p/[G] Menu Show - 02 [1080p].mkv",
        ] {
            let parsed = parse_title(&Path::new(p).file_stem().unwrap().to_string_lossy());
            assert!(!is_torrent_extra(p, &parsed, &names), "{p}");
        }
        for p in [
            "Preview/[G] Menu Show - 01 [1080p].mkv",
            "Preview.03/[G] Menu Show - 01 [1080p].mkv",
            "[G] Menu Show - 01 [Preview].mkv",
            "Menu Show/映像特典 - 01.mkv",
        ] {
            let parsed = parse_title(&Path::new(p).file_stem().unwrap().to_string_lossy());
            assert!(is_torrent_extra(p, &parsed, &names), "{p}");
        }
    }

    #[tokio::test]
    async fn pack_skips_owned_episodes_and_extras() {
        use super::super::engine::TorrentFile;
        let (tmp, db) = setup().await;
        let downloads = Downloads { db: &db };
        downloads.enqueue_selected(&tmp.path().join("dl")).await.unwrap();
        sqlx::raw_sql(
            "UPDATE anime SET name='Menu Show', name_cn='' WHERE id=1;
            UPDATE release SET episode=1, ep_to=3, is_batch=1, title='[G] Menu Show [01-03]' WHERE id=1;
            UPDATE download_task SET title='[G] Menu Show [01-03]', episode=NULL, info_hash='abc', attempts=1, state='downloading' WHERE id=1;
            INSERT INTO media_file (anime_id, title, episode, path, size, source)
                SELECT anime_id, 't', 1, '/old/1.mkv', 3, 'download' FROM download_task WHERE id=1",
        )
        .execute(&db)
        .await
        .unwrap();
        let file = |i: i32, p: &str| TorrentFile {
            index: i,
            ..TorrentFile::new(p, 5, 0.0)
        };
        let files = vec![
            file(0, "Menu Show/[G] Menu Show [01].mkv"),
            file(1, "Menu Show/[G] Menu Show [01].sc.ass"),
            file(2, "Menu Show/[G] Menu Show [02].mkv"),
            file(3, "Menu Show/[G] Menu Show [03].mkv"),
            file(4, "Menu Show/[G] Menu Show [NCOP].mkv"),
            file(5, "Menu Show/[G] Menu Show [CM01].mkv"),
        ];
        let tasks = downloads.unplanned().await.unwrap();
        assert_eq!(tasks.len(), 1);
        let mut skip = downloads.plan_skipped_files(&tasks[0], &files).await.unwrap();
        skip.sort_unstable();
        assert!(downloads.plan_probe(1, &files, false).await.unwrap().is_empty());
        let mut probe = downloads.plan_probe(1, &files, true).await.unwrap();
        probe.sort_unstable();
        assert_eq!(probe, skip);
        assert_eq!(skip, [0, 1, 4, 5], "媒体库已有第 1 集（含字幕）与附带视频不下载");
        downloads.set_files_planned(1).await.unwrap();
        assert!(downloads.unplanned().await.unwrap().is_empty());

        // 正片都已在媒体库：集号判断可疑，只跳过附带视频
        sqlx::raw_sql(
            "INSERT INTO media_file (anime_id, title, episode, path, size, source) SELECT anime_id, 't', 2, '/old/2.mkv', 3, 'download' FROM download_task WHERE id=1;
             INSERT INTO media_file (anime_id, title, episode, path, size, source) SELECT anime_id, 't', 3, '/old/3.mkv', 3, 'download' FROM download_task WHERE id=1",
        )
        .execute(&db)
        .await
        .unwrap();
        let mut skip = downloads.plan_skipped_files(&tasks[0], &files).await.unwrap();
        skip.sort_unstable();
        assert_eq!(skip, [4, 5]);
        // 只有一个视频时什么都不跳过
        assert!(downloads.plan_skipped_files(&tasks[0], &files[4..5]).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn interrupted_last_attempt_can_be_dispatched_again() {
        let (tmp, db) = setup().await;
        let downloads = Downloads { db: &db };
        downloads.enqueue_selected(tmp.path()).await.unwrap();
        sqlx::query("UPDATE download_task SET attempts = ?, dispatching = 1")
            .bind(MAX_ATTEMPTS)
            .execute(&db)
            .await
            .unwrap();
        downloads.recover_interrupted_dispatch(&FilesEngine(Vec::new())).await.unwrap();
        assert_eq!(downloads.get(1).await.unwrap().attempts, MAX_ATTEMPTS - 1);
        assert_eq!(downloads.get(1).await.unwrap().state, "queued");
        downloads.recover_interrupted_dispatch(&FilesEngine(Vec::new())).await.unwrap();
        assert_eq!(downloads.get(1).await.unwrap().attempts, MAX_ATTEMPTS - 1);
    }

    #[tokio::test]
    async fn seed_stop_marks_task_once() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(&tmp.path().join("dl")).await.unwrap();
        sqlx::query(
            "UPDATE download_task SET info_hash = 'abc', state = 'seeding', completed_at = CURRENT_TIMESTAMP, attempts = 1, organized = 1, up_speed = 9",
        )
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(d.seeding_tasks().await.unwrap(), [(1, "abc".to_owned(), true, false)]);
        sqlx::query("UPDATE download_task SET organized = 0").execute(&db).await.unwrap();
        d.set_seed_stopped(1, false, true).await.unwrap();
        assert!(d.seeding_tasks().await.unwrap().is_empty());
        sqlx::query("UPDATE download_task SET organized = 1, state = 'completed'")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(d.seeding_tasks().await.unwrap(), [(1, "abc".to_owned(), true, true)]);
        d.set_seed_stopped(1, true, false).await.unwrap();
        assert!(d.seeding_tasks().await.unwrap().is_empty());
        let t = d.get(1).await.unwrap();
        assert_eq!((t.state.as_str(), t.up_speed), ("completed", 0));
        assert!(t.organize_note.is_some());
    }

    async fn set_progress(db: &SqlitePool, id: i64, progress: f64) {
        sqlx::query("UPDATE download_task SET progress = ? WHERE id = ?")
            .bind(progress)
            .bind(id)
            .execute(db)
            .await
            .expect("progress");
    }

    #[tokio::test]
    async fn stalled_tasks_are_switched_to_the_given_release() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(&tmp.path().join("dl")).await.expect("enqueue");
        sqlx::query("UPDATE download_task SET state = 'downloading', attempts = 1, progress = 0.1")
            .execute(&db)
            .await
            .expect("u");
        let (window, gain) = (600, 0.2);
        // 第一轮只记下周期起点
        assert!(d.watch(2, window, gain).await.expect("start").is_empty());
        // 一个周期内进度增加够了：不换，重新开始周期
        set_progress(&db, 1, 0.35).await;
        assert!(d.watch(300, window, gain).await.expect("half").is_empty());
        assert!(d.watch(300, window, gain).await.expect("ok").is_empty());
        // 暂停期间不计时，恢复后从头开始
        sqlx::query("UPDATE download_task SET state = 'paused'").execute(&db).await.expect("u");
        assert!(d.watch(3600, window, gain).await.expect("paused").is_empty());
        sqlx::query("UPDATE download_task SET state = 'downloading'").execute(&db).await.expect("u");
        // 周期内只增加 15 个百分点：周期满时立即触发
        set_progress(&db, 1, 0.5).await;
        assert!(d.watch(599, window, gain).await.expect("not yet").is_empty());
        let due = d.watch(1, window, gain).await.expect("due");
        assert_eq!(due.len(), 1);
        assert!((due[0].gain() - 0.15).abs() < 1e-9);
        assert_eq!(due[0].primary.subscription_id, Some(1));
        // 手动选择的版本不自动换源
        sqlx::query("UPDATE release SET locked = 1 WHERE id = 1").execute(&db).await.expect("u");
        assert!(d.watch(window, window, gain).await.expect("locked").is_empty());
        sqlx::query("UPDATE release SET locked = 0 WHERE id = 1").execute(&db).await.expect("u");

        // 换源：替代版本在同一事务里选上，原版本忽略但任务继续下载，与新版本合为一组
        assert!(d.race(1, 3, "降级换源 · 1080p").await.expect("race"));
        let t = d.get(1).await.expect("get");
        assert!(t.racing && !t.superseded && t.state == "downloading");
        assert_eq!(t.race_with, None, "新版本的任务建立前不属于任何组");
        assert_eq!(statuses(&db).await, [(1, "ignored".to_owned()), (3, "selected".to_owned())]);
        assert!(d.orphaned().await.expect("orphaned").is_empty());
        // 替代版本已被选走时不换
        assert!(!d.race(1, 3, "x").await.expect("race again"));
    }

    async fn statuses(db: &SqlitePool) -> Vec<(i64, String)> {
        sqlx::query_as("SELECT id, status FROM release WHERE id IN (1, 3) ORDER BY id")
            .fetch_all(db)
            .await
            .expect("r")
    }

    /// 任务 1（资源 1）下载中换源到资源 3，资源 3 的任务已建立并派发；返回 (旧任务, 新任务)
    async fn racing_setup() -> (tempfile::TempDir, SqlitePool, i64, i64) {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(&tmp.path().join("dl")).await.expect("enqueue");
        sqlx::query("UPDATE download_task SET state = 'downloading', attempts = 1")
            .execute(&db)
            .await
            .expect("u");
        let (old,): (i64,) = sqlx::query_as("SELECT id FROM download_task WHERE release_id = 1")
            .fetch_one(&db)
            .await
            .expect("old");
        assert!(d.race(old, 3, "换源").await.expect("race"));
        d.enqueue_selected(&tmp.path().join("dl")).await.expect("enqueue new");
        let (new,): (i64,) = sqlx::query_as("SELECT id FROM download_task WHERE release_id = 3")
            .fetch_one(&db)
            .await
            .expect("new");
        sqlx::query("UPDATE download_task SET state = 'downloading', attempts = 1 WHERE id = ?")
            .bind(new)
            .execute(&db)
            .await
            .expect("u");
        (tmp, db, old, new)
    }

    #[tokio::test]
    async fn dead_sources_in_a_race_are_found_one_at_a_time() {
        let (_tmp, db, old, new) = racing_setup().await;
        let d = Downloads { db: &db };
        let window = 600;
        // 原来源已下 50%，新来源 0%
        set_progress(&db, old, 0.5).await;
        // 第一轮只开始计时
        assert!(d.dead_sources(2, window).await.expect("start").is_empty());
        assert!(d.dead_sources(window - 10, window).await.expect("not yet").is_empty());
        // 满一个周期：新来源增量不足 1% 且总进度不足 10%，判为零进度；原来源总进度已过 10%，不算
        let dead = d.dead_sources(10, window).await.expect("due");
        assert_eq!(dead.iter().map(|(_, id)| *id).collect::<Vec<_>>(), [new]);
        // 有进度（增量达到 1%）的来源不算，并重新开始计时
        d.restart_member(new).await.expect("restart");
        set_progress(&db, new, 0.02).await;
        assert!(d.dead_sources(window, window).await.expect("moving").is_empty());
        // 两个来源都没进度时，一组一次只返回一个
        set_progress(&db, old, 0.05).await;
        d.restart_member(old).await.expect("restart");
        assert_eq!(d.dead_sources(window, window).await.expect("both").len(), 1);
        // 暂停的来源不计时
        sqlx::query("UPDATE download_task SET state = 'paused'").execute(&db).await.expect("u");
        assert!(d.dead_sources(window * 10, window).await.expect("paused").is_empty());
    }

    #[tokio::test]
    async fn reset_episode_clears_only_that_episode() {
        let (_tmp, db, old, new) = racing_setup().await;
        let d = Downloads { db: &db };
        // 两个来源属于同一集
        sqlx::query("UPDATE release SET episode = 1, locked = 1 WHERE id = 3")
            .execute(&db)
            .await
            .expect("u");
        let tasks: Vec<i64> = d.episode_tasks(1, 1).await.expect("tasks").iter().map(|t| t.id).collect();
        assert_eq!(tasks, [old, new], "并行来源（换下的旧版本）排在主任务（新选的版本）之前");
        assert!(d.episode_tasks(1, 2).await.expect("other").is_empty());
        for id in tasks {
            d.remove(id).await.expect("remove");
        }
        let svc = crate::subscription::service::SubscriptionService::new(&db);
        assert_eq!(svc.reset_episode(1, 1).await.expect("reset"), 2);
        let rows: Vec<(i64, String, Option<String>, bool)> = sqlx::query_as("SELECT id, status, select_reason, locked FROM release ORDER BY id")
            .fetch_all(&db)
            .await
            .expect("r");
        assert_eq!(rows[0], (1, "available".to_owned(), None, false));
        assert_eq!(rows[2], (3, "available".to_owned(), None, false));
        assert_eq!(rows[1].1, "selected", "其他集不受影响");
    }

    #[tokio::test]
    async fn original_wins_when_it_finishes_first() {
        let (_tmp, db, old, new) = racing_setup().await;
        let d = Downloads { db: &db };
        // 并行中的旧任务下完前不整理
        sqlx::query("UPDATE download_task SET completed_at = CURRENT_TIMESTAMP, state = 'completed' WHERE id = ?")
            .bind(old)
            .execute(&db)
            .await
            .expect("u");
        assert!(d.unorganized_completed().await.expect("unorganized").is_empty());
        assert!(d.settle_races().await.expect("settle").is_empty());
        let t = d.get(old).await.expect("get");
        assert!(!t.racing);
        assert_eq!(statuses(&db).await, [(1, "selected".to_owned()), (3, "ignored".to_owned())]);
        assert_eq!(d.unorganized_completed().await.expect("unorganized"), [old]);
        // 新版本的未完成任务由孤儿清理移除
        assert_eq!(d.orphaned().await.expect("orphaned"), [new]);
    }

    #[tokio::test]
    async fn replacement_wins_when_it_finishes_first() {
        let (_tmp, db, old, new) = racing_setup().await;
        let d = Downloads { db: &db };
        sqlx::query("UPDATE download_task SET completed_at = CURRENT_TIMESTAMP, state = 'completed' WHERE id = ?")
            .bind(new)
            .execute(&db)
            .await
            .expect("u");
        // 主任务一下完，另一个来源立即移除，不等整理
        assert_eq!(d.orphaned().await.expect("orphaned"), [old]);
        // 旧任务随后也下完：作废，不整理，交给调用方移除
        sqlx::query("UPDATE download_task SET completed_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(old)
            .execute(&db)
            .await
            .expect("u");
        assert_eq!(d.settle_races().await.expect("settle"), [old]);
        assert_eq!(statuses(&db).await, [(1, "ignored".to_owned()), (3, "selected".to_owned())]);
        assert_eq!(d.unorganized_completed().await.expect("unorganized"), [new], "只整理主任务");
    }

    #[tokio::test]
    async fn original_is_restored_when_replacement_is_dropped() {
        let (_tmp, db, old, new) = racing_setup().await;
        let d = Downloads { db: &db };
        assert_eq!(d.fix_races().await.expect("fix"), 0);
        // 用户删除了新版本的任务：这一集没有选中的版本，旧任务转正
        d.remove(new).await.expect("remove");
        assert_eq!(d.fix_races().await.expect("fix"), 1);
        assert!(!d.get(old).await.expect("get").racing);
        assert_eq!(statuses(&db).await, [(1, "selected".to_owned()), (3, "ignored".to_owned())]);
        assert!(d.orphaned().await.expect("orphaned").is_empty());
    }

    #[tokio::test]
    async fn primary_wins_when_both_finish_in_the_same_round() {
        let (_tmp, db, old, new) = racing_setup().await;
        let d = Downloads { db: &db };
        sqlx::query("UPDATE download_task SET completed_at = CURRENT_TIMESTAMP WHERE id IN (?, ?)")
            .bind(old)
            .bind(new)
            .execute(&db)
            .await
            .expect("u");
        // 只整理一次：另一个来源作废，不再整理
        assert_eq!(d.settle_races().await.expect("settle"), [old]);
        assert_eq!(d.unorganized_completed().await.expect("unorganized"), [new]);
        assert_eq!(statuses(&db).await, [(1, "ignored".to_owned()), (3, "selected".to_owned())]);
    }

    #[tokio::test]
    async fn racing_sources_show_as_one_group_and_only_the_first_takes_a_slot() {
        let (_tmp, db, old, new) = racing_setup().await;
        let d = Downloads { db: &db };
        sqlx::query("UPDATE download_task SET info_hash = 'h' || id").execute(&db).await.expect("u");
        assert_eq!(d.get(old).await.expect("old").race_with, Some(new));
        let ids = |g: Vec<DownloadTask>| g.into_iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids(d.group_of(new).await.expect("group")), [new, old]);
        assert_eq!(ids(d.group_of(old).await.expect("group")), [new, old], "从任一来源都找到整组，主任务在前");
        // 较早的来源（原任务）占用常规名额，换源追加的来源不占
        assert_eq!(d.extra_hashes().await.expect("extra"), [format!("h{new}")]);
        // 组解散后不再有额外来源
        sqlx::query("UPDATE download_task SET completed_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(new)
            .execute(&db)
            .await
            .expect("u");
        assert!(d.extra_hashes().await.expect("extra").is_empty());
        assert_eq!(ids(d.group_of(new).await.expect("group")), [new]);
    }

    #[tokio::test]
    async fn racing_groups_are_not_watched_again() {
        let (_tmp, db, old, new) = racing_setup().await;
        let d = Downloads { db: &db };
        // 每集只换一次：已在并行下载的组再怎么停滞也不再换源
        set_progress(&db, old, 0.3).await;
        set_progress(&db, new, 0.1).await;
        assert!(d.watch(2, 600, 0.2).await.expect("start").is_empty());
        assert!(d.watch(86_400, 600, 0.2).await.expect("still").is_empty());
        // 多出的来源仍会被清理（留下载得多的）
        sqlx::query("INSERT INTO release (id, subscription_id, guid, title, torrent_url, info_hash, episode, status) VALUES (4, 1, 'g4', 't', 'magnet:?x', 'h4', 1, 'available')")
            .execute(&db)
            .await
            .expect("r");
        assert!(d.race(new, 4, "换源").await.expect("race"));
        sqlx::query("UPDATE download_task SET downloaded = CASE WHEN id = ? THEN 10 ELSE 5 END")
            .bind(old)
            .execute(&db)
            .await
            .expect("u");
        assert_eq!(d.orphaned().await.expect("orphaned"), [new]);
    }

    #[tokio::test]
    async fn original_does_not_follow_a_batch() {
        let (_tmp, db, old, new) = racing_setup().await;
        let d = Downloads { db: &db };
        d.remove(new).await.expect("remove");
        // 这一集改由覆盖它的合集提供：原任务不跟随合集，交给孤儿清理
        sqlx::query("INSERT INTO release (id, subscription_id, guid, title, torrent_url, episode, ep_to, is_batch, status) VALUES (9, 1, 'g9', 't', 'magnet:?x', 1, 12, 1, 'selected')")
            .execute(&db)
            .await
            .expect("batch");
        assert_eq!(d.fix_races().await.expect("fix"), 1);
        assert!(!d.get(old).await.expect("get").racing);
        assert_eq!(statuses(&db).await, [(1, "ignored".to_owned()), (3, "ignored".to_owned())]);
        assert_eq!(d.orphaned().await.expect("orphaned"), [old]);
    }

    #[tokio::test]
    async fn undispatchable_tasks_are_switched_like_slow_ones() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(&tmp.path().join("dl")).await.expect("enqueue");
        let (id,): (i64,) = sqlx::query_as("SELECT id FROM download_task WHERE release_id = 1")
            .fetch_one(&db)
            .await
            .expect("id");
        let fail = |attempts: i64| {
            sqlx::query("UPDATE download_task SET state = 'error', attempts = ?, error = '下载到的不是有效的种子文件', dispatch_fatal = 1 WHERE id = ?")
                .bind(attempts)
                .bind(id)
                .execute(&db)
        };
        // 入队时已从资源带上 info_hash（蜜柑等站点的种子地址自带），不影响判断
        assert_eq!(d.get(id).await.expect("get").info_hash.as_deref(), Some("h1"));
        // 还在重试中、进过内核的都不算；手动选择的坏种也要处理
        fail(2).await.expect("u");
        assert!(d.undispatchable().await.expect("list").is_empty());
        fail(MAX_ATTEMPTS).await.expect("u");
        sqlx::query("UPDATE download_task SET dispatched_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .expect("u");
        assert!(d.undispatchable().await.expect("list").is_empty());
        sqlx::query("UPDATE download_task SET dispatched_at = NULL WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .expect("u");
        sqlx::query("UPDATE release SET locked = 1 WHERE id = 1").execute(&db).await.expect("u");
        assert_eq!(d.undispatchable().await.expect("list").iter().map(|t| t.id).collect::<Vec<_>>(), [id]);

        // 清理坏种：任务记录删除，资源忽略，替代版本选上
        {
            // 最近一次是网络故障（断网等）、与另一条任务是同一个种子的都不算
            sqlx::query("UPDATE download_task SET error = ?, dispatch_fatal = 0 WHERE id = ?")
                .bind(DUPLICATE_TORRENT)
                .bind(id)
                .execute(&db)
                .await
                .expect("u");
            assert!(d.undispatchable().await.expect("list").is_empty());
            assert!(!d.discard_undispatchable(id, Some((3, "x"))).await.expect("guard"));
            // 用户刚点了重试：不换
            fail(MAX_ATTEMPTS).await.expect("u");
            d.retry(id).await.expect("retry");
            assert!(!d.discard_undispatchable(id, Some((3, "x"))).await.expect("guard"));
            assert_eq!(statuses(&db).await, [(1, "selected".to_owned()), (3, "available".to_owned())]);
            fail(MAX_ATTEMPTS).await.expect("u");
        }
        assert!(d.discard_undispatchable(id, Some((3, "坏种换源 · 1080p"))).await.expect("discard"));
        assert!(d.get(id).await.is_err(), "坏种记录已删除");
        assert_eq!(statuses(&db).await, [(1, "ignored".to_owned()), (3, "selected".to_owned())]);
        assert!(d.undispatchable().await.expect("list").is_empty());
    }

    #[tokio::test]
    async fn old_bad_torrent_records_are_purged() {
        let (tmp, db) = setup().await;
        let d = Downloads { db: &db };
        d.enqueue_selected(tmp.path()).await.expect("enqueue");
        let id = d.list().await.expect("list")[0].id;
        sqlx::query("UPDATE download_task SET superseded = 1, state = 'error', dispatch_fatal = 1 WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .expect("u");
        // 进过内核的已换源记录不动
        sqlx::query("UPDATE download_task SET dispatched_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .expect("u");
        assert_eq!(d.purge_bad_records().await.expect("purge"), 0);
        sqlx::query("UPDATE download_task SET dispatched_at = NULL WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .expect("u");
        assert_eq!(d.purge_bad_records().await.expect("purge"), 1);
        assert!(d.list().await.expect("list").is_empty());
    }
}
