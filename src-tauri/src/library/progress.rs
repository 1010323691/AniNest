//! 剧集级观看进度：本地播放页、桌面 mpv、网页与在线播放共用。
//!
//! - 身份是「番剧 ID + 规范剧集键」：正片 `ep:12`、小数集 `ep:12.5`、特别篇 `sp:1`；不同类型、非整数集号不会合并
//! - 旧的 `playback_history`（按媒体文件）保留：本地文件的读写照旧，并同步一份到剧集记录；
//!   剧集记录也接到之后入库的新文件上，先在线看、后入库仍读同一进度
//! - `seq` 是宿主时间基准上的写入序号（微秒）：较旧的异步写回不覆盖新状态；已看只能被显式「标为未看」撤销

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::core::{AppError, AppResult};

/// 看到这个比例算看完（与 `Library::save_progress` 一致）
const FINISH_RATIO: f64 = 0.92;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EpisodeKind {
    /// 正片
    Ep,
    /// 特别篇（SP / OVA 等，Bangumi 章节类型 1）
    Sp,
}

/// 规范剧集键
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EpisodeKey {
    pub kind: EpisodeKind,
    /// 集号的规范文本：整数不带小数点，小数保留原精度（`12.5`）
    pub number: String,
}

impl EpisodeKey {
    pub fn new(kind: EpisodeKind, number: f64) -> Self {
        Self {
            kind,
            number: format_number(number),
        }
    }

    pub fn main(ep: i64) -> Self {
        Self {
            kind: EpisodeKind::Ep,
            number: ep.to_string(),
        }
    }

    /// 正片的整数集号（媒体库文件只记整数集号）
    pub fn main_episode(&self) -> Option<i64> {
        (self.kind == EpisodeKind::Ep).then(|| self.number.parse().ok()).flatten()
    }

    pub fn as_number(&self) -> f64 {
        self.number.parse().unwrap_or(0.0)
    }

    pub fn parse(s: &str) -> AppResult<Self> {
        let invalid = || AppError::validation("episodeKey", "剧集标识无效");
        let (kind, n) = s.split_once(':').ok_or_else(invalid)?;
        let kind = match kind {
            "ep" => EpisodeKind::Ep,
            "sp" => EpisodeKind::Sp,
            _ => return Err(invalid()),
        };
        let number: f64 = n.parse().map_err(|_| invalid())?;
        if !number.is_finite() || !(0.0..=100_000.0).contains(&number) {
            return Err(invalid());
        }
        Ok(Self::new(kind, number))
    }
}

impl std::fmt::Display for EpisodeKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.kind {
            EpisodeKind::Ep => "ep",
            EpisodeKind::Sp => "sp",
        };
        write!(f, "{kind}:{}", self.number)
    }
}

fn format_number(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        // 去掉浮点误差带来的长尾：保留至多 3 位小数
        let s = format!("{n:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub position: f64,
    pub duration: Option<f64>,
    pub finished: bool,
    /// 最近一次保存的时间（SQLite 时间格式）
    pub updated_at: String,
}

/// 一部番所有剧集的进度：剧集记录与媒体文件的旧记录合并，按最近保存的为准；已看任一来源都算
pub async fn of_anime(db: &SqlitePool, anime_id: i64) -> AppResult<HashMap<String, Progress>> {
    let mut out: HashMap<String, Progress> = HashMap::new();
    let rows: Vec<(String, f64, Option<f64>, bool, String)> =
        sqlx::query_as("SELECT episode_key, position, duration, finished, updated_at FROM episode_progress WHERE anime_id = ?")
            .bind(anime_id)
            .fetch_all(db)
            .await?;
    for (key, position, duration, finished, updated_at) in rows {
        out.insert(
            key,
            Progress {
                position,
                duration,
                finished,
                updated_at,
            },
        );
    }
    // 还没同步到剧集记录的旧媒体进度（升级前的记录）
    let legacy: Vec<(i64, f64, Option<f64>, bool, String)> = sqlx::query_as(
        "SELECT m.episode, h.position, h.duration, h.finished, h.updated_at FROM media_file m JOIN playback_history h ON h.media_file_id = m.id
         WHERE m.anime_id = ? AND m.episode IS NOT NULL AND h.reset=0 ORDER BY h.updated_at",
    )
    .bind(anime_id)
    .fetch_all(db)
    .await?;
    for (ep, position, duration, finished, updated_at) in legacy {
        let key = EpisodeKey::main(ep).to_string();
        match out.get_mut(&key) {
            Some(p) => {
                // 较旧版本的已看记录不能覆盖用户后来显式清空的共同状态。
                if !p.finished && p.position == 0. && p.updated_at >= updated_at {
                    continue;
                }
                if updated_at > p.updated_at {
                    p.position = position;
                    p.duration = duration.or(p.duration);
                    p.updated_at = updated_at;
                }
                p.finished |= finished;
            }
            None => {
                out.insert(
                    key,
                    Progress {
                        position,
                        duration,
                        finished,
                        updated_at,
                    },
                );
            }
        }
    }
    Ok(out)
}

/// 统一使用宿主时间。微秒序号比旧客户端写入的毫秒序号大，即使旧设备时钟快了几秒也能立即接续。
pub fn host_seq() -> i64 {
    chrono::Utc::now().timestamp_micros()
}

/// 保存一集的进度。`seq` 比已存的小（较旧的异步写回）时忽略；普通进度保存不会把已看改回未看
pub async fn save(db: &SqlitePool, anime_id: i64, key: &EpisodeKey, position: f64, duration: Option<f64>, ended: bool, seq: i64) -> AppResult<bool> {
    let finished = ended || duration.is_some_and(|d| d > 0.0 && position / d >= FINISH_RATIO);
    let position = if finished { 0.0 } else { position.max(0.0) };
    let mut tx = db.begin().await?;
    let now = media_timestamp();
    let res = sqlx::query(
        "INSERT INTO episode_progress (anime_id, episode_key, position, duration, finished, seq, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(anime_id, episode_key) DO UPDATE SET position = excluded.position,
           duration = COALESCE(excluded.duration, episode_progress.duration),
           finished = MAX(episode_progress.finished, excluded.finished), seq = excluded.seq, updated_at = excluded.updated_at
         WHERE excluded.seq > episode_progress.seq",
    )
    .bind(anime_id)
    .bind(key.to_string())
    .bind(position)
    .bind(duration)
    .bind(finished)
    .bind(seq)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    if res.rows_affected() > 0
        && let Some(ep) = key.main_episode()
    {
        mirror_to_media(&mut tx, anime_id, ep, position, duration, finished, &now).await?;
    }
    tx.commit().await?;
    Ok(res.rows_affected() > 0)
}

/// 手动标记已看 / 未看（同时改共同状态与对应的媒体记录，之后较旧的写回不会把它复原）
pub async fn set_watched(db: &SqlitePool, anime_id: i64, keys: &[EpisodeKey], watched: bool, seq: i64) -> AppResult<()> {
    let mut tx = db.begin().await?;
    for key in keys {
        let marked_at = media_timestamp();
        sqlx::query(
            "INSERT INTO episode_progress (anime_id, episode_key, position, finished, seq, updated_at) VALUES (?, ?, 0, ?, ?, ?)
             ON CONFLICT(anime_id, episode_key) DO UPDATE SET position = 0, finished = excluded.finished, seq = MAX(episode_progress.seq + 1, excluded.seq),
               duration = CASE WHEN excluded.finished THEN episode_progress.duration ELSE NULL END,
               updated_at = excluded.updated_at",
        )
        .bind(anime_id)
        .bind(key.to_string())
        .bind(watched)
        .bind(seq)
        .bind(&marked_at)
        .execute(&mut *tx)
        .await?;
        // 同步到该集的本地文件，语义与 `Library::set_watched` 一致：手动标记记 `marked_at`，
        // 标为未看留下 `reset` 记录（不删行），以免待入库进度或导入把旧的已看状态带回来
        if let Some(ep) = key.main_episode() {
            let sql = if watched {
                "INSERT INTO playback_history (media_file_id, position, finished, updated_at, marked_at)
                 SELECT id, 0, 1, ?, ? FROM media_file WHERE anime_id = ? AND episode = ?
                 ON CONFLICT(media_file_id) DO UPDATE SET position = 0, finished = 1,
                     updated_at = CASE WHEN playback_history.reset = 1 THEN excluded.updated_at ELSE playback_history.updated_at END,
                     marked_at = excluded.marked_at, reset = 0"
            } else {
                "INSERT INTO playback_history (media_file_id, position, finished, updated_at, marked_at, reset)
                 SELECT id, 0, 0, ?, ?, 1 FROM media_file WHERE anime_id = ? AND episode = ?
                 ON CONFLICT(media_file_id) DO UPDATE SET position = 0, duration = NULL, finished = 0,
                     marked_at = excluded.marked_at, reset = 1"
            };
            sqlx::query(sql)
                .bind(&marked_at)
                .bind(&marked_at)
                .bind(anime_id)
                .bind(ep)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// 在本地写入的同一事务中推进序号，拒绝仍在途的旧播放回调（包括 mpv 与手动重置）。
pub(super) async fn mirror_from_media(db: &mut sqlx::SqliteConnection, media_id: i64) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO episode_progress (anime_id, episode_key, position, duration, finished, seq, updated_at)
         SELECT m.anime_id, 'ep:' || m.episode, h.position, h.duration, h.finished, ?, COALESCE(h.marked_at,h.updated_at)
         FROM media_file m JOIN playback_history h ON h.media_file_id=m.id
         WHERE m.id=? AND m.anime_id IS NOT NULL AND m.episode IS NOT NULL
         ON CONFLICT(anime_id,episode_key) DO UPDATE SET position=excluded.position, duration=excluded.duration,
           finished=excluded.finished, seq=MAX(episode_progress.seq+1,excluded.seq), updated_at=excluded.updated_at",
    )
    .bind(host_seq())
    .bind(media_id)
    .execute(db)
    .await?;
    Ok(())
}

/// 媒体播放记录的时间格式（与 `Library::save_progress` 一致）
fn media_timestamp() -> String {
    chrono::Utc::now().format("%Y-%m-%d %H:%M:%S%.9f").to_string()
}

/// 剧集记录写回该集的本地文件（让媒体库视图里的已看、继续播放一致）。
/// 与 `Library::save_progress` 相同：真实播放清除手动标记与重置标记
async fn mirror_to_media(
    db: &mut sqlx::SqliteConnection,
    anime_id: i64,
    ep: i64,
    position: f64,
    duration: Option<f64>,
    finished: bool,
    now: &str,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO playback_history (media_file_id, position, duration, finished, updated_at)
         SELECT id, ?, ?, ?, ? FROM media_file WHERE anime_id = ? AND episode = ? AND deleted = 0
         ON CONFLICT(media_file_id) DO UPDATE SET position = excluded.position, duration = COALESCE(excluded.duration, playback_history.duration),
           finished = MAX(playback_history.finished, excluded.finished), updated_at = excluded.updated_at, marked_at = NULL, reset = 0",
    )
    .bind(position)
    .bind(duration)
    .bind(finished)
    .bind(now)
    .bind(anime_id)
    .bind(ep)
    .execute(db)
    .await?;
    Ok(())
}

/// 在入库、匹配归属和导入备份的同一事务内接续较新的剧集记录，保留较新的本地手动标记。
pub(crate) async fn attach_to_media(db: &mut sqlx::SqliteConnection, media_id: Option<i64>) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO playback_history (media_file_id, position, duration, finished, updated_at, marked_at, reset)
         SELECT m.id, e.position, e.duration, e.finished, e.updated_at,
           CASE WHEN e.finished=0 AND e.position=0 THEN e.updated_at END, (e.finished=0 AND e.position=0)
         FROM media_file m
         JOIN episode_progress e ON e.anime_id = m.anime_id AND e.episode_key = 'ep:' || m.episode
         WHERE m.deleted = 0 AND (? IS NULL OR m.id = ?)
         ON CONFLICT(media_file_id) DO UPDATE SET position=excluded.position,duration=excluded.duration,
           finished=excluded.finished,updated_at=excluded.updated_at,marked_at=excluded.marked_at,reset=excluded.reset
         WHERE COALESCE(playback_history.marked_at, playback_history.updated_at) < excluded.updated_at",
    )
    .bind(media_id)
    .bind(media_id)
    .execute(db)
    .await?;
    Ok(())
}

/// 账号同步合并出的进度写入本机，并让该集的本地文件一致。调用方已比较过新旧，这里直接覆盖；
/// 序号推到现在，合并前发出的播放回调不会再把它改回去
pub(crate) async fn apply_synced(db: &mut sqlx::SqliteConnection, anime_id: i64, key: &EpisodeKey, p: &Progress) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO episode_progress (anime_id, episode_key, position, duration, finished, seq, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(anime_id, episode_key) DO UPDATE SET position = excluded.position, duration = excluded.duration,
           finished = excluded.finished, seq = MAX(episode_progress.seq + 1, excluded.seq), updated_at = excluded.updated_at",
    )
    .bind(anime_id)
    .bind(key.to_string())
    .bind(p.position)
    .bind(p.duration)
    .bind(p.finished)
    .bind(host_seq())
    .bind(&p.updated_at)
    .execute(&mut *db)
    .await?;
    let Some(episode) = key.main_episode() else { return Ok(()) };
    let reset = !p.finished && p.position <= 0.0;
    sqlx::query(
        "INSERT INTO playback_history (media_file_id, position, duration, finished, updated_at, marked_at, reset)
         SELECT id, ?, ?, ?, ?, ?, ? FROM media_file WHERE anime_id = ? AND episode = ? AND deleted = 0
         ON CONFLICT(media_file_id) DO UPDATE SET position = excluded.position, duration = excluded.duration,
           finished = excluded.finished, updated_at = excluded.updated_at, marked_at = excluded.marked_at, reset = excluded.reset",
    )
    .bind(p.position)
    .bind(p.duration)
    .bind(p.finished)
    .bind(&p.updated_at)
    .bind(reset.then_some(&p.updated_at))
    .bind(reset)
    .bind(anime_id)
    .bind(episode)
    .execute(db)
    .await?;
    Ok(())
}

/// 升级前只记在媒体文件上的进度补进剧集记录，账号同步才看得到
pub(crate) async fn backfill_from_media(db: &SqlitePool) -> AppResult<()> {
    let ids: Vec<(i64,)> = sqlx::query_as(
        "SELECT DISTINCT m.anime_id FROM media_file m JOIN playback_history h ON h.media_file_id = m.id
         WHERE m.anime_id IS NOT NULL AND m.episode IS NOT NULL AND h.reset = 0
           AND NOT EXISTS (SELECT 1 FROM episode_progress e WHERE e.anime_id = m.anime_id AND e.episode_key = 'ep:' || m.episode)",
    )
    .fetch_all(db)
    .await?;
    for (id,) in ids {
        for (key, p) in of_anime(db, id).await? {
            sqlx::query(
                "INSERT OR IGNORE INTO episode_progress (anime_id, episode_key, position, duration, finished, seq, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(id)
            .bind(key)
            .bind(p.position)
            .bind(p.duration)
            .bind(p.finished)
            .bind(host_seq())
            .bind(p.updated_at)
            .execute(db)
            .await?;
        }
    }
    Ok(())
}

/// 一部番已看完的正片集号（剧集记录与媒体记录合并）
pub async fn watched_main_episodes(db: &SqlitePool, anime_id: i64) -> AppResult<std::collections::BTreeSet<i64>> {
    Ok(of_anime(db, anime_id)
        .await?
        .into_iter()
        .filter(|(_, p)| p.finished)
        .filter_map(|(k, _)| EpisodeKey::parse(&k).ok().and_then(|k| k.main_episode()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_keep_kind_and_fraction_apart() {
        assert_eq!(EpisodeKey::new(EpisodeKind::Ep, 12.0).to_string(), "ep:12");
        assert_eq!(EpisodeKey::new(EpisodeKind::Ep, 12.5).to_string(), "ep:12.5");
        assert_eq!(EpisodeKey::new(EpisodeKind::Sp, 1.0).to_string(), "sp:1");
        assert_ne!(EpisodeKey::parse("ep:12.5").unwrap(), EpisodeKey::parse("ep:12").unwrap());
        assert_ne!(EpisodeKey::parse("sp:1").unwrap(), EpisodeKey::parse("ep:1").unwrap());
        assert_eq!(EpisodeKey::parse("ep:12.0").unwrap().to_string(), "ep:12");
        assert_eq!(EpisodeKey::parse("ep:12.5").unwrap().main_episode(), None);
        assert!(EpisodeKey::parse("x:1").is_err());
        assert!(EpisodeKey::parse("ep:NaN").is_err());
    }

    async fn db() -> (tempfile::TempDir, SqlitePool) {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = crate::database::connect(&tmp.path().join("t.db")).await.expect("db");
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番')")
            .execute(&db)
            .await
            .expect("a");
        (tmp, db)
    }

    #[tokio::test]
    async fn stale_writes_do_not_override_and_finished_is_sticky() {
        let (_tmp, db) = db().await;
        let k = EpisodeKey::main(2);
        assert!(save(&db, 1, &k, 100.0, Some(1400.0), false, 10).await.unwrap());
        assert!(!save(&db, 1, &k, 50.0, Some(1400.0), false, 5).await.unwrap(), "较旧的写回被忽略");
        assert_eq!(of_anime(&db, 1).await.unwrap()["ep:2"].position, 100.0);
        save(&db, 1, &k, 1390.0, Some(1400.0), false, 11).await.unwrap();
        assert!(of_anime(&db, 1).await.unwrap()["ep:2"].finished);
        save(&db, 1, &k, 10.0, Some(1400.0), false, 12).await.unwrap();
        assert!(of_anime(&db, 1).await.unwrap()["ep:2"].finished, "普通进度不把已看复位");
        set_watched(&db, 1, std::slice::from_ref(&k), false, 13).await.unwrap();
        assert!(!of_anime(&db, 1).await.unwrap()["ep:2"].finished);
        assert!(!save(&db, 1, &k, 1390.0, Some(1400.0), true, 12).await.unwrap(), "标为未看之后，旧回调不得复原");
        assert!(!of_anime(&db, 1).await.unwrap()["ep:2"].finished);
    }

    #[tokio::test]
    async fn online_progress_follows_the_episode_into_the_library() {
        let (_tmp, db) = db().await;
        save(&db, 1, &EpisodeKey::main(2), 0.0, Some(1400.0), true, 1).await.unwrap();
        // 在线看完第 2 集，正式库里有未看的第 1 集
        sqlx::query("INSERT INTO media_file (id, anime_id, title, episode, path, size, source) VALUES (1, 1, 't', 1, '/l/1.mkv', 1, 'scan')")
            .execute(&db)
            .await
            .unwrap();
        let watched = watched_main_episodes(&db, 1).await.unwrap();
        assert!(watched.contains(&2) && !watched.contains(&1), "在线已看第 2 集不抵消本地未看的第 1 集");
        // 第 2 集之后入库：接上同一进度
        sqlx::query("INSERT INTO media_file (id, anime_id, title, episode, path, size, source) VALUES (2, 1, 't', 2, '/l/2.mkv', 1, 'download')")
            .execute(&db)
            .await
            .unwrap();
        attach_to_media(&mut db.acquire().await.unwrap(), Some(2)).await.unwrap();
        let (finished,): (bool,) = sqlx::query_as("SELECT finished FROM playback_history WHERE media_file_id = 2")
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(finished);
        // 本地播放第 1 集同步到剧集记录
        crate::library::service::Library { db: &db }
            .save_progress(1, 300.0, Some(1400.0), false)
            .await
            .unwrap();
        assert_eq!(of_anime(&db, 1).await.unwrap()["ep:1"].position, 300.0);
    }

    #[tokio::test]
    async fn online_marks_keep_the_media_reset_marker() {
        let (_tmp, db) = db().await;
        sqlx::query("INSERT INTO media_file (id, anime_id, title, episode, path, size, source) VALUES (1, 1, 't', 1, '/l/1.mkv', 1, 'scan')")
            .execute(&db)
            .await
            .unwrap();
        let k = EpisodeKey::main(1);
        let row = || async {
            sqlx::query_as::<_, (bool, bool, Option<String>)>("SELECT finished, reset, marked_at FROM playback_history WHERE media_file_id = 1")
                .fetch_one(&db)
                .await
                .unwrap()
        };
        set_watched(&db, 1, std::slice::from_ref(&k), true, 1).await.unwrap();
        let (finished, reset, marked) = row().await;
        assert!(finished && !reset && marked.is_some(), "手动已看记下标记时间");
        set_watched(&db, 1, std::slice::from_ref(&k), false, 2).await.unwrap();
        let (finished, reset, _) = row().await;
        assert!(!finished && reset, "标为未看保留重置记录而不是删除");
        save(&db, 1, &k, 300.0, Some(1400.0), false, 3).await.unwrap();
        let (_, reset, marked) = row().await;
        assert!(!reset && marked.is_none(), "真实播放清除手动与重置标记");
    }
}
