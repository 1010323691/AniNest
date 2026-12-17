//! 本地媒体库：登记媒体文件、扫描与导入、完整性检查、删除到回收站。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use sqlx::{FromRow, SqlitePool};

use super::fsutil::{
    discard_registered, inside_library, is_subtitle, is_video, long_path, sanitize_component, special_path, staged_trash_file, subtitle_lang, subtitle_path,
};
use super::series::Folder;
use crate::core::{AppError, AppResult};
use crate::providers::release_parser::parse_title;

#[derive(Debug, Clone, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct MediaFile {
    pub id: i64,
    pub anime_id: Option<i64>,
    pub title: String,
    pub episode: Option<i64>,
    pub path: String,
    pub size: i64,
    pub source: String,
    pub missing: bool,
    pub trash_pending: bool,
    pub added_at: String,
    pub position: Option<f64>,
    pub duration: Option<f64>,
    pub finished: Option<bool>,
    /// 最近一次播放（保存进度）的时间，没播过为空
    pub played_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct LibraryEntry {
    /// 番剧 ID；未匹配到番剧的本地文件为空，按标题分组
    pub anime_id: Option<i64>,
    pub title: String,
    pub cover: Option<String>,
    pub episodes: i64,
    pub watched: i64,
    pub total_size: i64,
    pub trash_pending: bool,
    pub last_added: String,
    pub last_played: Option<String>,
    /// 还没看完的集（文件仍在）
    pub unwatched: i64,
    /// 上次观看之后新入库、还没播放过的集；从没看过的番为 0
    pub new_episodes: i64,
    /// 最近播放的那一集的集号；没播过或该文件没有集号时为空
    pub last_episode: Option<i64>,
    /// 最近播放的那一集是否已看完
    pub last_finished: Option<bool>,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub added: usize,
    pub missing: usize,
    /// 导入时自动匹配到 Bangumi 条目的番剧数（只有导入会做）
    pub matched: usize,
    /// 导入后仍未识别、需要手动匹配的番剧数
    pub unmatched: usize,
    /// 因为有了文件而自动追番的番剧数
    pub followed: usize,
    /// 这次新登记的文件归到的番剧（自动追番用，不发给前端）
    #[serde(skip)]
    pub anime_ids: Vec<i64>,
}

/// 目录路径加上结尾分隔符，按前缀筛选「这个目录下的文件」时不会误中同名前缀的兄弟目录
fn dir_prefix(root: &Path) -> String {
    let mut prefix = root.to_string_lossy().into_owned();
    if !prefix.ends_with(std::path::MAIN_SEPARATOR) {
        prefix.push(std::path::MAIN_SEPARATOR);
    }
    prefix
}

const MEDIA_SELECT: &str = "SELECT m.id, m.anime_id, m.title, m.episode, m.path, m.size, m.source, m.missing, m.trash_pending, m.added_at,
    h.position, h.duration, h.finished, h.updated_at AS played_at
    FROM media_file m LEFT JOIN playback_history h ON h.media_file_id = m.id AND h.reset = 0";

struct FileObservation {
    size: Option<i64>,
    trash_pending: bool,
}

impl FileObservation {
    fn read(path: &Path, was_pending: bool) -> Self {
        let size = std::fs::symlink_metadata(long_path(path))
            .ok()
            .filter(|metadata| metadata.is_file() && metadata.len() > 0)
            .map(|metadata| i64::try_from(metadata.len()).unwrap_or(i64::MAX));
        let trash_pending = match staged_trash_file(path) {
            Ok(Some(_)) => true,
            // 磁盘暂时离线时不能把已知暂存当成已回收。原路径上的文件已恢复后可清除标记。
            Ok(None) => was_pending && size.is_none(),
            Err(_) => was_pending,
        };
        Self { size, trash_pending }
    }

    async fn save(&self, tx: &mut sqlx::SqliteConnection, id: i64, path: &str) -> AppResult<()> {
        sqlx::query("UPDATE media_file SET missing = ?, size = COALESCE(?, size), trash_pending = ? WHERE id = ? AND path = ? AND deleted = 0")
            .bind(self.size.is_none())
            .bind(self.size)
            .bind(self.trash_pending)
            .bind(id)
            .bind(path)
            .execute(&mut *tx)
            .await?;
        Ok(())
    }
}

/// (媒体文件 ID, 来源, 路径, 集数, 目录名, 年份, 季数, 系列第一季 ID, 位置已由系列整理确认)
type MigrateRow = (
    i64,
    String,
    String,
    Option<i64>,
    String,
    Option<String>,
    Option<i64>,
    i64,
    Option<String>,
    Option<i64>,
    bool,
);

pub struct Library<'a> {
    pub db: &'a SqlitePool,
}

impl Library<'_> {
    #[allow(clippy::too_many_arguments)]
    pub async fn register(
        &self,
        anime_id: Option<i64>,
        title: &str,
        episode: Option<i64>,
        path: &Path,
        size: u64,
        source: &str,
        task_id: Option<i64>,
    ) -> AppResult<()> {
        let mut tx = self.db.begin().await?;
        // 同一路径换成新版本时归属新任务，保持媒体 ID 和观看记录。
        let (id, owner, title, episode): (i64, Option<i64>, String, Option<i64>) = sqlx::query_as(
            "INSERT INTO media_file (anime_id, title, episode, path, size, source, task_id) VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(path) DO UPDATE SET size = excluded.size, missing = 0, deleted = 0, anime_id = COALESCE(excluded.anime_id, media_file.anime_id),
             episode = COALESCE(excluded.episode, media_file.episode),
             task_id = COALESCE(excluded.task_id, media_file.task_id),
             source = CASE WHEN excluded.task_id IS NOT NULL THEN excluded.source ELSE media_file.source END
             RETURNING id, anime_id, title, episode",
        )
        .bind(anime_id)
        .bind(title)
        .bind(episode)
        .bind(path.to_string_lossy().as_ref())
        .bind(i64::try_from(size).unwrap_or(i64::MAX))
        .bind(source)
        .bind(task_id)
        .fetch_one(&mut *tx)
        .await?;
        if let Some(ep) = episode {
            Self::inherit_history(&mut tx, id, owner, &title, ep, true).await?;
            Self::restore_pending(&mut tx, Some(id)).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// 同一集重新入库时保留旧进度。
    async fn inherit_history(
        tx: &mut sqlx::SqliteConnection,
        id: i64,
        anime_id: Option<i64>,
        title: &str,
        episode: i64,
        replace_deleted: bool,
    ) -> AppResult<()> {
        // 同集的新增版本可从已有文件继承进度；已播放的版本仍保留自己的进度。
        sqlx::query(
            "INSERT INTO playback_history (media_file_id, position, duration, finished, updated_at, marked_at, reset)
             SELECT ?, h.position, h.duration, h.finished, h.updated_at, h.marked_at, h.reset
             FROM media_file m JOIN playback_history h ON h.media_file_id = m.id
             WHERE m.id <> ? AND m.episode = ? AND m.anime_id IS ?
               AND (m.anime_id IS NOT NULL OR m.title = ?)
               AND ((? AND (m.deleted = 1 OR (m.anime_id IS NOT NULL AND m.missing = 1)))
                    OR (m.anime_id IS NOT NULL AND m.deleted = 0 AND NOT EXISTS (
                        SELECT 1 FROM playback_history current WHERE current.media_file_id = ?
                    )))
             ORDER BY COALESCE(h.marked_at, h.updated_at) DESC, m.id DESC LIMIT 1
             ON CONFLICT(media_file_id) DO UPDATE SET
                 position = excluded.position, duration = excluded.duration,
                 finished = excluded.finished, updated_at = excluded.updated_at, marked_at = excluded.marked_at, reset = excluded.reset
             WHERE COALESCE(playback_history.marked_at, playback_history.updated_at) < COALESCE(excluded.marked_at, excluded.updated_at)",
        )
        .bind(id)
        .bind(id)
        .bind(episode)
        .bind(anime_id)
        .bind(title)
        .bind(replace_deleted)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if replace_deleted {
            sqlx::query("DELETE FROM media_file WHERE deleted = 1 AND id <> ? AND episode = ? AND anime_id IS ? AND (anime_id IS NOT NULL OR title = ?)")
                .bind(id)
                .bind(episode)
                .bind(anime_id)
                .bind(title)
                .execute(&mut *tx)
                .await?;
        }
        Ok(())
    }

    /// 为已登记的各版本恢复进度（包括暂时离线的文件），尚未登记的集暂存到入库或匹配。
    pub async fn restore_pending(tx: &mut sqlx::SqliteConnection, media_id: Option<i64>) -> AppResult<u64> {
        let updated = sqlx::query(
            "INSERT INTO playback_history (media_file_id, position, duration, finished, updated_at, marked_at, reset)
             SELECT m.id, p.position, p.duration, p.finished, p.updated_at, p.marked_at, p.reset
             FROM pending_playback p JOIN media_file m ON m.anime_id = p.anime_id AND m.episode = p.episode
             WHERE m.deleted = 0 AND (? IS NULL OR m.id = ?)
             ON CONFLICT(media_file_id) DO UPDATE SET position = excluded.position, duration = excluded.duration,
                 finished = excluded.finished, updated_at = excluded.updated_at, marked_at = excluded.marked_at, reset = excluded.reset
             WHERE COALESCE(playback_history.marked_at, playback_history.updated_at) < COALESCE(excluded.marked_at, excluded.updated_at)",
        )
        .bind(media_id)
        .bind(media_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        sqlx::query(
            "DELETE FROM pending_playback WHERE EXISTS (
                SELECT 1 FROM media_file m WHERE m.anime_id = pending_playback.anime_id AND m.episode = pending_playback.episode
                 AND m.deleted = 0 AND (? IS NULL OR m.id = ?)
             )",
        )
        .bind(media_id)
        .bind(media_id)
        .execute(&mut *tx)
        .await?;
        super::progress::attach_to_media(tx, media_id).await?;
        Ok(updated)
    }

    pub async fn entries(&self) -> AppResult<Vec<LibraryEntry>> {
        Ok(sqlx::query_as::<_, LibraryEntry>(
            // 已删除但看过的集（deleted）仍计入集数与已看数，删掉看完的集后进度不倒退
            "WITH f AS (
                SELECT m.*, h.finished, h.updated_at AS played, COALESCE(CAST(m.anime_id AS TEXT), 't:' || m.title) AS k
                FROM media_file m LEFT JOIN playback_history h ON h.media_file_id = m.id AND h.reset = 0
                WHERE m.missing = 0 OR m.trash_pending = 1 OR (m.deleted = 1 AND h.finished = 1)
             ), lp AS (SELECT k, MAX(played) AS last_played FROM f GROUP BY k)
             SELECT f.anime_id, COALESCE(NULLIF(a.name_cn, ''), a.name, f.title) AS title, a.cover,
                    COUNT(*) AS episodes, SUM(CASE WHEN f.finished = 1 THEN 1 ELSE 0 END) AS watched,
                    SUM(CASE WHEN f.missing = 0 THEN f.size ELSE 0 END) AS total_size, MAX(f.trash_pending) AS trash_pending,
                    MAX(f.added_at) AS last_added, lp.last_played,
                    SUM(CASE WHEN f.missing = 0 AND COALESCE(f.finished, 0) = 0 THEN 1 ELSE 0 END) AS unwatched,
                    SUM(CASE WHEN f.missing = 0 AND f.played IS NULL AND lp.last_played IS NOT NULL AND f.added_at > lp.last_played THEN 1 ELSE 0 END) AS new_episodes,
                    MAX(CASE WHEN f.played = lp.last_played THEN f.episode END) AS last_episode,
                    MAX(CASE WHEN f.played = lp.last_played THEN COALESCE(f.finished, 0) END) AS last_finished
             FROM f JOIN lp ON lp.k = f.k LEFT JOIN anime a ON a.id = f.anime_id
             GROUP BY f.k
             HAVING SUM(CASE WHEN f.missing = 0 OR f.trash_pending = 1 THEN 1 ELSE 0 END) > 0
             ORDER BY lp.last_played IS NULL, lp.last_played DESC, MAX(f.added_at) DESC",
        )
        .fetch_all(self.db)
        .await?)
    }

    pub async fn files_of(&self, anime_id: Option<i64>, title: &str) -> AppResult<Vec<MediaFile>> {
        let q = match anime_id {
            Some(_) => format!("{MEDIA_SELECT} WHERE m.anime_id = ? AND m.deleted = 0 ORDER BY m.episode IS NULL, m.episode, m.path"),
            None => format!("{MEDIA_SELECT} WHERE m.anime_id IS NULL AND m.title = ? AND m.deleted = 0 ORDER BY m.episode IS NULL, m.episode, m.path"),
        };
        let query = sqlx::query_as::<_, MediaFile>(sqlx::AssertSqlSafe(q));
        let query = match anime_id {
            Some(id) => query.bind(id),
            None => query.bind(title),
        };
        Ok(query.fetch_all(self.db).await?)
    }

    pub async fn file(&self, id: i64) -> AppResult<MediaFile> {
        sqlx::query_as::<_, MediaFile>(sqlx::AssertSqlSafe(format!("{MEDIA_SELECT} WHERE m.id = ?")))
            .bind(id)
            .fetch_optional(self.db)
            .await?
            .ok_or(AppError::NotFound)
    }

    /// 记录播放进度；播放到 92% 以上或自然播完视为看完。
    pub async fn save_progress(&self, media_id: i64, position: f64, duration: Option<f64>, ended: bool) -> AppResult<()> {
        let mut tx = self.db.begin().await?;
        let finished = ended || duration.is_some_and(|d| d > 0.0 && position / d >= 0.92);
        let position = if finished { 0.0 } else { position.max(0.0) };
        sqlx::query(
            "INSERT INTO playback_history (media_file_id, position, duration, finished, updated_at) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(media_file_id) DO UPDATE SET position = excluded.position, duration = COALESCE(excluded.duration, playback_history.duration),
             finished = MAX(playback_history.finished, excluded.finished), updated_at = excluded.updated_at, marked_at = NULL, reset = 0",
        )
        .bind(media_id)
        .bind(position)
        .bind(duration)
        .bind(finished)
        .bind(chrono::Utc::now().format("%Y-%m-%d %H:%M:%S%.9f").to_string())
        .execute(&mut *tx)
        .await?;
        super::progress::mirror_from_media(&mut tx, media_id).await?;
        tx.commit().await?;
        Ok(())
    }

    /// 手动标记已看 / 未看。批量清除进度时可同时清除同集的离线版本。
    pub async fn set_watched(&self, ids: &[i64], watched: bool, all_versions: bool) -> AppResult<()> {
        let mut tx = self.db.begin().await?;
        let marked_at = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S%.9f").to_string();
        for id in ids {
            if watched {
                sqlx::query(
                    "INSERT INTO playback_history (media_file_id, position, finished, updated_at, marked_at) VALUES (?, 0, 1, ?, ?)
                     ON CONFLICT(media_file_id) DO UPDATE SET position = 0, finished = 1,
                         updated_at = CASE WHEN playback_history.reset = 1 THEN excluded.updated_at ELSE playback_history.updated_at END,
                         marked_at = excluded.marked_at, reset = 0",
                )
                .bind(id)
                .bind(&marked_at)
                .bind(&marked_at)
                .execute(&mut *tx)
                .await?;
            } else {
                sqlx::query(
                    "INSERT INTO playback_history (media_file_id, position, finished, updated_at, marked_at, reset)
                     SELECT m.id, 0, 0, ?, ?, 1 FROM media_file selected JOIN media_file m
                       ON m.id = selected.id OR (? AND m.anime_id = selected.anime_id AND m.episode = selected.episode)
                     WHERE selected.id = ?
                     ON CONFLICT(media_file_id) DO UPDATE SET position = 0, duration = NULL, finished = 0,
                         marked_at = excluded.marked_at, reset = 1",
                )
                .bind(&marked_at)
                .bind(&marked_at)
                .bind(all_versions)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            }
            super::progress::mirror_from_media(&mut tx, *id).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// 同一部番的下一集（集数更大且文件存在）。
    pub async fn next_episode(&self, media_id: i64) -> AppResult<Option<MediaFile>> {
        self.adjacent_episode(media_id, true).await
    }

    /// 同一部番的上一集 / 下一集（文件存在）；同一条目下可能有多季，按（季, 集）排序，季数取自文件位置
    pub async fn adjacent_episode(&self, media_id: i64, forward: bool) -> AppResult<Option<MediaFile>> {
        let cur = self.file(media_id).await?;
        if cur.episode.is_none() {
            return Ok(None);
        }
        let key = |f: &MediaFile| (season_of(Path::new(&f.path)), f.episode.unwrap_or(0));
        let here = key(&cur);
        let files = self.files_of(cur.anime_id, &cur.title).await?;
        let candidates = files.into_iter().filter(|f| !f.missing && f.id != cur.id && f.episode.is_some());
        Ok(if forward {
            candidates.filter(|f| key(f) > here).min_by_key(|f| (key(f), f.id))
        } else {
            candidates.filter(|f| key(f) < here).max_by_key(|f| (key(f), -f.id))
        })
    }

    /// 把未识别的本地番剧（按标题分组）归到一个番剧条目下；条目须已在 `anime` 表中。返回改动的文件数
    pub async fn match_title(&self, title: &str, anime_id: i64) -> AppResult<u64> {
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let files: Vec<(i64, String, bool, bool)> = sqlx::query_as("SELECT id, path, deleted, missing FROM media_file WHERE anime_id IS NULL AND title = ?")
            .bind(title)
            .fetch_all(&mut *tx)
            .await?;
        // 当前卡片由仍在库中的文件划分。旧记录只有能确认属同一季或同一部电影时才一起匹配。
        let has_present = files.iter().any(|(_, _, deleted, missing)| !deleted && !missing);
        let mut anchors = files.iter().filter(|(_, _, deleted, missing)| !deleted && (!has_present || !missing));
        let Some((_, path, _, _)) = anchors.next() else { return Ok(0) };
        let group = match_group(Path::new(path));
        for (_, other, _, _) in anchors {
            let other = match_group(Path::new(other));
            if other == group {
                continue;
            }
            return Err(if matches!((&group, other), (MatchGroup::Season(_), MatchGroup::Season(_))) {
                AppError::validation_t("title", "rescanSeasonGroups", &[], "请先重新扫描媒体库，再分别匹配每一季")
            } else {
                AppError::validation_t("title", "rescanFilmGroups", &[], "请先重新扫描媒体库，再分别匹配每部剧场版")
            });
        }
        let mut matched = 0;
        for (id, path, deleted, _) in &files {
            if match_group(Path::new(path)) != group {
                continue;
            }
            let episode: Option<i64> =
                sqlx::query_scalar("UPDATE media_file SET anime_id = ?, episode = CASE WHEN ? THEN 1 ELSE episode END WHERE id = ? RETURNING episode")
                    .bind(anime_id)
                    .bind(matches!(group, MatchGroup::Film(..)))
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await?;
            if !deleted {
                matched += 1;
                if let Some(episode) = episode {
                    Self::inherit_history(&mut tx, *id, Some(anime_id), title, episode, false).await?;
                }
            }
        }
        Self::restore_pending(&mut tx, None).await?;
        tx.commit().await?;
        Ok(matched)
    }

    /// 某个目录下仍未识别的番名，每个番名附一条文件路径（用来取目录里的年份）
    pub async fn unmatched_under(&self, root: &Path) -> AppResult<Vec<(String, String)>> {
        let prefix = dir_prefix(root);
        Ok(sqlx::query_as(
            "SELECT title, MIN(path) FROM media_file WHERE anime_id IS NULL AND deleted = 0 AND substr(path, 1, ?) = ? GROUP BY title ORDER BY title",
        )
        .bind(prefix.chars().count() as i64)
        .bind(&prefix)
        .fetch_all(self.db)
        .await?)
    }

    /// 把一个未识别的番名归到番剧（自动匹配用）：与扫描相同，`Season NN` 目录与标准文件名按系列换算到对应的那一部；
    /// 找不到那一季的条目时宁可留着不认，也不把续作的集算进第一季。返回归属的文件数
    pub async fn assign_title(&self, root: &Path, title: &str, anime_id: i64) -> AppResult<Vec<i64>> {
        let prefix = dir_prefix(root);
        let rows: Vec<(i64, String, Option<i64>)> =
            sqlx::query_as("SELECT id, path, episode FROM media_file WHERE anime_id IS NULL AND deleted = 0 AND title = ? AND substr(path, 1, ?) = ?")
                .bind(title)
                .bind(prefix.chars().count() as i64)
                .bind(&prefix)
                .fetch_all(self.db)
                .await?;
        let film = super::series::folder(self.db, anime_id)
            .await?
            .and_then(|folder| folder.film_path(Path::new(""), "mkv"))
            .and_then(|path| film_key(&path));
        let mut targets = Vec::new();
        for (id, path, episode) in rows {
            let path = Path::new(&path);
            let season = season_of(path);
            let target = if let Some(key) = film_key(path) {
                (film.as_ref() == Some(&key)).then_some((anime_id, Some(1)))
            } else if season > 1 || is_standard_layout(path) {
                match super::series::season_of_series(self.db, anime_id, i64::from(season), episode, title_without_season_group(title)).await? {
                    Some(hit) => Some(hit),
                    None if season <= 1 => Some((anime_id, episode)),
                    None => None,
                }
            } else {
                Some((anime_id, episode))
            };
            if let Some((aid, ep)) = target {
                targets.push((id, aid, ep));
            }
        }
        if targets.is_empty() {
            return Ok(Vec::new());
        }
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let mut assigned = Vec::new();
        for (id, aid, ep) in targets {
            let result = sqlx::query("UPDATE media_file SET anime_id = ?, episode = ? WHERE id = ? AND anime_id IS NULL AND title = ? AND deleted = 0")
                .bind(aid)
                .bind(ep)
                .bind(id)
                .bind(title)
                .execute(&mut *tx)
                .await?;
            if result.rows_affected() > 0 {
                if let Some(episode) = ep {
                    Self::inherit_history(&mut tx, id, Some(aid), title, episode, false).await?;
                }
                assigned.push(aid);
            }
        }
        Self::restore_pending(&mut tx, None).await?;
        tx.commit().await?;
        Ok(assigned)
    }

    /// 番剧是否还有文件（没被删除的都算，暂时找不到的也算，比如网络盘没挂上）；删光了就该取消追番
    pub async fn has_files(&self, anime_id: i64) -> AppResult<bool> {
        let row: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM media_file WHERE anime_id = ? AND deleted = 0 LIMIT 1")
            .bind(anime_id)
            .fetch_optional(self.db)
            .await?;
        Ok(row.is_some())
    }

    /// 文件已从磁盘移走后移除登记：有观看记录的保留为「已删除」，同一集重新入库时接上记录（见 [`Self::register`]）
    pub async fn forget(&self, id: i64) -> AppResult<()> {
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("DELETE FROM media_move WHERE media_file_id = ? OR video_move_id IN (SELECT id FROM media_move WHERE media_file_id = ?)")
            .bind(id)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let watched: Option<(i64,)> = sqlx::query_as("SELECT 1 FROM playback_history WHERE media_file_id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        if watched.is_some() {
            sqlx::query("UPDATE media_file SET deleted = 1, missing = 1, trash_pending = 0 WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        } else {
            sqlx::query("DELETE FROM media_file WHERE id = ?").bind(id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// 同 [`Self::forget`]，按路径
    pub async fn forget_path(&self, path: &Path) -> AppResult<()> {
        let row: Option<(i64,)> = sqlx::query_as("SELECT id FROM media_file WHERE path = ?")
            .bind(path.to_string_lossy().as_ref())
            .fetch_optional(self.db)
            .await?;
        match row {
            Some((id,)) => self.forget(id).await,
            None => Ok(()),
        }
    }

    /// 扫描目录并登记新文件；同时检查已登记文件是否仍存在。
    pub async fn scan(&self, root: &Path, source: &str) -> AppResult<ScanReport> {
        let names = self.anime_names().await?;
        let series_names = self.series_names().await?;
        let films = self.film_names().await?;
        let root = root.to_path_buf();
        let root_name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let found = tokio::task::spawn_blocking(move || walk_videos(&root, 6))
            .await
            .map_err(|e| AppError::Platform(e.to_string()))?;
        // 先探测旧路径，便于新登记的文件继承同一集已缺失版本的播放记录。
        let mut report = ScanReport {
            missing: self.check_integrity().await?,
            ..ScanReport::default()
        };
        for (path, size, rel) in found {
            let known: Option<(Option<i64>,)> = sqlx::query_as("SELECT anime_id FROM media_file WHERE path = ? AND deleted = 0")
                .bind(path.to_string_lossy().as_ref())
                .fetch_optional(self.db)
                .await?;
            if matches!(known, Some((Some(_),))) {
                continue;
            }
            let (mut title, mut episode) = identify_in(&rel, &root_name);
            let dir = rel.components().next().and_then(|c| c.as_os_str().to_str()).unwrap_or_default();
            let film = film_key(&path);
            let year = if let Some((_, leaf)) = &film {
                title = strip_year(leaf).to_owned();
                None
            } else if season_dir(dir) || rel.parent() == Some(Path::new("")) {
                split_year(&root_name).1
            } else {
                split_year(dir).1
            };
            let key = normalize(&title);
            let season = season_of(&path);
            let mut anime_id = names.get(&key).and_then(|candidates| pick_local_title(candidates, year));
            let series_root = (season > 1)
                .then(|| series_names.get(&(key, season)).and_then(|candidates| pick_local_title(candidates, year)))
                .flatten();
            if let Some(key) = &film {
                anime_id = match films.get(key).map(Vec::as_slice) {
                    Some([id]) => Some(*id),
                    _ => None,
                };
                episode = Some(1);
            } else if let (Some(root), true) = (anime_id.or(series_root), season > 1 || is_standard_layout(&path)) {
                match super::series::season_of_series(self.db, root, i64::from(season), episode, &title).await? {
                    Some((id, ep)) => {
                        anime_id = Some(id);
                        episode = ep;
                    }
                    None if season > 1 => anime_id = None,
                    None => {}
                }
            }
            if anime_id.is_none() {
                if let Some((series, leaf)) = &film {
                    title = format!("{series} / {leaf}");
                } else {
                    if let Some(year) = year {
                        title = format!("{title} ({year})");
                    }
                    if season > 1 {
                        title = format!("{title} / Season {season:02}");
                    }
                }
                if known.is_some() {
                    let film_episode = film.as_ref().map(|_| 1);
                    sqlx::query(
                        "UPDATE media_file SET title = ?, episode = COALESCE(?, episode)
                         WHERE path = ? AND (title <> ? OR (? IS NOT NULL AND episode IS NOT ?)) AND anime_id IS NULL",
                    )
                    .bind(&title)
                    .bind(film_episode)
                    .bind(path.to_string_lossy().as_ref())
                    .bind(&title)
                    .bind(film_episode)
                    .bind(film_episode)
                    .execute(self.db)
                    .await?;
                    continue;
                }
            }
            self.register(anime_id, &title, episode, &path, size, source, None).await?;
            report.added += usize::from(known.is_none());
            report.anime_ids.extend(anime_id);
        }
        Ok(report)
    }

    /// 标记已不存在或大小为 0 的文件，返回这次新发现缺失的文件数（一直缺失的不重复计数，免得每次打开都提示）。
    pub async fn check_integrity(&self) -> AppResult<usize> {
        let rows: Vec<(i64, String, bool, i64, bool)> = sqlx::query_as("SELECT id, path, missing, size, trash_pending FROM media_file WHERE deleted = 0")
            .fetch_all(self.db)
            .await?;
        let probed = tokio::task::spawn_blocking(move || {
            rows.into_iter()
                .filter_map(|(id, path, missing, size, pending)| {
                    let current = FileObservation::read(Path::new(&path), pending);
                    (current.size.is_none() != missing || current.size.is_some_and(|bytes| bytes != size) || current.trash_pending != pending)
                        .then_some((id, path, current, missing))
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|e| AppError::Platform(e.to_string()))?;
        let missing = probed
            .iter()
            .filter(|(_, _, now, was)| now.size.is_none() && !now.trash_pending && !*was)
            .count();
        let mut tx = self.db.begin().await?;
        for (id, path, observation, _) in probed {
            observation.save(&mut tx, id, &path).await?;
        }
        Self::restore_pending(&mut tx, None).await?;
        tx.commit().await?;
        Ok(missing)
    }

    /// 删除媒体文件，先回收或完成此前未完成的跨卷操作，再移除登记。
    pub async fn delete_file(&self, id: i64, library_dir: &Path, resume_only: bool) -> AppResult<()> {
        let f = self.file(id).await?;
        let path = PathBuf::from(&f.path);
        let lib = library_dir.to_path_buf();
        let pending = f.trash_pending;
        let result = tokio::task::spawn_blocking(move || {
            discard_registered(&path, &lib, pending || resume_only).map_err(|err| (err, FileObservation::read(&path, pending)))
        })
        .await
        .map_err(|e| AppError::Platform(e.to_string()))?;
        if let Err((error, observation)) = result {
            let mut db = self.db.acquire().await?;
            observation.save(&mut db, id, &f.path).await?;
            return Err(AppError::Platform(format!("无法删除文件：{error}")));
        }
        self.forget(id).await
    }

    /// 预检取消追番时要删除的媒体库文件是否可删（父目录可写）。任一文件不可删时立刻报错，避免先删下载任务后半途失败。
    pub async fn check_delete_anime(&self, anime_id: i64, library_dir: &Path) -> AppResult<()> {
        let own: Vec<(String, bool)> = sqlx::query_as("SELECT path, trash_pending FROM media_file WHERE anime_id = ? AND deleted = 0")
            .bind(anime_id)
            .fetch_all(self.db)
            .await?;
        if own.is_empty() {
            return Ok(());
        }
        let others: Vec<(String,)> = sqlx::query_as("SELECT path FROM media_file WHERE anime_id IS NOT ? AND deleted = 0")
            .bind(anime_id)
            .fetch_all(self.db)
            .await?;
        let root = library_dir.to_path_buf();
        tokio::task::spawn_blocking(move || -> AppResult<()> {
            let root = match std::fs::canonicalize(long_path(&root)) {
                Ok(root) => root,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => {
                    return Err(AppError::Platform(format!(
                        "无法访问媒体库目录 {}：{e}。请检查目录权限或 Docker 的 PUID/PGID 配置",
                        root.display()
                    )));
                }
            };
            let protected: HashSet<_> = others.iter().filter_map(|(p,)| std::fs::canonicalize(long_path(Path::new(p))).ok()).collect();
            let mut checked_dirs = HashSet::new();
            let mut unwritable = Vec::new();
            for (original, was_pending) in own {
                if was_pending {
                    continue;
                }
                let path = long_path(Path::new(&original));
                match std::fs::symlink_metadata(&path) {
                    Ok(m) if m.is_file() => {}
                    Ok(_) => continue,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => {
                        unwritable.push(format!("{original}（{e}）"));
                        continue;
                    }
                }
                let file = match std::fs::canonicalize(&path) {
                    Ok(f) => f,
                    Err(e) => {
                        unwritable.push(format!("{original}（{e}）"));
                        continue;
                    }
                };
                if !file.starts_with(&root) || protected.contains(&file) {
                    continue;
                }
                if let Some(parent) = file.parent() {
                    let parent_buf = parent.to_path_buf();
                    if checked_dirs.insert(parent_buf) && !dir_writable(parent) {
                        unwritable.push(format!("{original}（所在目录 {} 无写权限）", parent.display()));
                    }
                }
            }
            if !unwritable.is_empty() {
                return Err(AppError::Platform(format_delete_failures(&unwritable)));
            }
            Ok(())
        })
        .await
        .map_err(|e| AppError::Platform(e.to_string()))?
    }

    /// 取消追番时清理已登记的库内文件与直属字幕。库外文件只移除登记。
    /// 逐个删除并收集失败项：已删文件照常移除登记，删不掉的保留登记并在最后统一报错。
    pub async fn delete_anime(&self, anime_id: i64, library_dir: &Path) -> AppResult<usize> {
        let own: Vec<(i64, String, bool)> = sqlx::query_as("SELECT id, path, trash_pending FROM media_file WHERE anime_id = ? AND deleted = 0")
            .bind(anime_id)
            .fetch_all(self.db)
            .await?;
        let others: Vec<(String,)> = sqlx::query_as("SELECT path FROM media_file WHERE anime_id IS NOT ? AND deleted = 0")
            .bind(anime_id)
            .fetch_all(self.db)
            .await?;
        let root = library_dir.to_path_buf();
        let (removed, deleted_ids, observations, failed) = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
            let root = match std::fs::canonicalize(long_path(&root)) {
                Ok(root) => Some(root),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e),
            };
            let protected: HashSet<_> = others.iter().filter_map(|(p,)| std::fs::canonicalize(long_path(Path::new(p))).ok()).collect();
            let mut removed = 0;
            let mut deleted_ids = Vec::new();
            let mut observations = Vec::new();
            let mut failed = Vec::new();
            for (id, original, was_pending) in own {
                let observation = FileObservation::read(Path::new(&original), was_pending);
                let pending = observation.trash_pending;
                if pending || was_pending {
                    observations.push((id, original.clone(), observation));
                }
                if pending {
                    continue;
                }
                let Some(root) = &root else {
                    deleted_ids.push(id);
                    continue;
                };
                let path = long_path(Path::new(&original));
                // 目录符号链接可以指向库外；登记路径变成符号链接或目录时也不删除其目标。
                match std::fs::symlink_metadata(&path) {
                    Ok(m) if m.is_file() => {}
                    Ok(_) => {
                        deleted_ids.push(id);
                        continue;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        deleted_ids.push(id);
                        continue;
                    }
                    Err(e) => {
                        failed.push(format!("{original}（{e}）"));
                        continue;
                    }
                }
                let file = match std::fs::canonicalize(&path) {
                    Ok(file) => file,
                    Err(e) => {
                        failed.push(format!("{original}（{e}）"));
                        continue;
                    }
                };
                if file.starts_with(root) && !protected.contains(&file) {
                    match remove_with_subtitles(&file) {
                        Ok(()) => {
                            removed += 1;
                            deleted_ids.push(id);
                            prune_empty_dirs(file.parent(), root);
                        }
                        Err(e) => {
                            failed.push(format!("{original}（{e}）"));
                        }
                    }
                } else {
                    deleted_ids.push(id);
                }
            }
            Ok((removed, deleted_ids, observations, failed))
        })
        .await
        .map_err(|e| AppError::Platform(e.to_string()))??;
        let mut tx = self.db.begin().await?;
        for (id, path, observation) in observations {
            observation.save(&mut tx, id, &path).await?;
        }
        for id in deleted_ids {
            sqlx::query("DELETE FROM media_file WHERE id = ? AND trash_pending = 0")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        if !failed.is_empty() {
            return Err(AppError::Platform(format_delete_failures(&failed)));
        }
        Ok(removed)
    }

    /// 把媒体库目录里由本程序下载整理、已知番剧的文件改成统一命名（含同名外挂字幕），并清理空的旧目录。
    /// 用户自己扫描或导入的文件只在已是标准命名（含 Specials）、已解析系列时挪进系列目录，其余不动。衍生作品挪进系列的 Specials。续作挪进第一季的系列目录（见 [`super::series`]）；
    /// 尚未解析系列时季数取番名里的季数标记，否则沿用原路径中的 `Season NN`。
    /// 先把改名计划写入 `media_move` 再执行，中途中断时下次启动补完。可重复执行，返回改名的视频数。
    pub async fn migrate_layout(&self, library_dir: &Path) -> AppResult<usize> {
        // 集数整体平移时，前一个文件的目标可能要等后一个文件先挪走才空出来：多跑几轮直到没有进展
        let mut total = 0;
        loop {
            let n = self.migrate_pass(library_dir).await?;
            total += n;
            if n == 0 {
                break;
            }
        }
        Ok(total)
    }

    async fn migrate_pass(&self, library_dir: &Path) -> AppResult<usize> {
        let mut moved = self.finish_moves(library_dir).await?;
        let rows: Vec<MigrateRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT m.id, m.source, m.path, m.episode, {}, sr.root_id, m.series_managed FROM media_file m JOIN anime a ON a.id = m.anime_id
             LEFT JOIN anime_series sr ON sr.anime_id = a.id WHERE m.missing = 0 AND m.trash_pending = 0
               AND (m.source = 'download' OR sr.season IS NOT NULL)
               AND NOT EXISTS (SELECT 1 FROM media_move mm WHERE mm.media_file_id = m.id)",
            super::series::FOLDER_COLUMNS
        )))
        .fetch_all(self.db)
        .await?;
        // 各系列里每部番自己的目录（旧规则或尚未归入系列时的位置）：从这些目录挪进系列目录是正常整理
        let members: Vec<(i64, String, Option<String>)> = sqlx::query_as(
            "SELECT sr.root_id, COALESCE(NULLIF(a.name_cn, ''), a.name), substr(a.air_date, 1, 4) FROM anime_series sr JOIN anime a ON a.id = sr.anime_id",
        )
        .fetch_all(self.db)
        .await?;
        let mut own_dirs: HashMap<i64, Vec<PathBuf>> = HashMap::new();
        for (root, title, year) in members {
            let dir = Folder::from_row(title, year.as_deref(), None, 0).show_dir(library_dir);
            own_dirs.entry(root).or_default().push(dir);
        }
        for (id, source, path, episode, title, year, season, offset, film, root_id, managed) in rows {
            let old = PathBuf::from(&path);
            if !old.starts_with(library_dir) || title.trim().is_empty() {
                continue;
            }
            // 扫描、导入的文件只在已是标准命名（`Season NN/… - SxxEyy`）时按系列目录挪动，其余不动
            if source != "download" && !is_standard_layout(&old) {
                continue;
            }
            let lib = library_dir.to_path_buf();
            let marked = crate::subscription::matching::season_number(&title);
            let mut folder = Folder::from_row(title, year.as_deref(), season, offset).with_film(film);
            if season.is_none() && marked.is_none() {
                folder.season = season_of(&old);
            }
            // 扫描、导入的文件归属是按目录名猜的：`Season 02` 下的文件在续作未入库时会被记到第一季名下。
            // 还没由系列整理确认过位置时，原季号（非 0、1）与目标季号不同的只有在本系列某部番自己的目录里
            // （旧规则整理的位置，如「刀剑神域 爱丽丝篇 (2018)/Season 02」）才挪；系列目录本身或用户自建的目录里的不动，免得改错季号。
            // 程序挪过或已在正确位置的文件（`series_managed`）归属已确认，规则变化时照常挪
            // 临时识别出的电影路径必须与所属系列及片名都吻合，才标记为已确认。
            if source != "download"
                && !managed
                && let Some(key) = film_key(&old)
                && folder.film_path(library_dir, "mkv").and_then(|path| film_key(&path)).as_ref() != Some(&key)
            {
                continue;
            }
            if source != "download" && !managed {
                let stem = old.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let old_season = standard_episode(&stem).map_or(-1, |(s, _)| s);
                if old_season > 1 && old_season != i64::from(folder.season) {
                    let old_show = old.parent().and_then(Path::parent).map(Path::to_path_buf);
                    let target = folder.show_dir(library_dir);
                    let from_member = old_show
                        .as_ref()
                        .is_some_and(|d| *d != target && root_id.and_then(|r| own_dirs.get(&r)).is_some_and(|dirs| dirs.contains(d)));
                    if !from_member {
                        continue;
                    }
                }
            }
            let plan = tokio::task::spawn_blocking(move || plan_moves(&lib, &old, &folder, episode))
                .await
                .map_err(|e| AppError::Platform(e.to_string()))?;
            let Some(moves) = plan else { continue };
            if moves.is_empty() {
                // 已在应在的位置：归属得到确认
                if !managed {
                    sqlx::query("UPDATE media_file SET series_managed = 1 WHERE id = ?")
                        .bind(id)
                        .execute(self.db)
                        .await?;
                }
                continue;
            }
            let mut tx = self.db.begin().await?;
            let mut video_move_id = None;
            for (from, to) in &moves {
                let entry = sqlx::query("INSERT INTO media_move (media_file_id, old_path, new_path, video_move_id) VALUES (?, ?, ?, ?)")
                    .bind(video_move_id.is_none().then_some(id))
                    .bind(from.to_string_lossy().as_ref())
                    .bind(to.to_string_lossy().as_ref())
                    .bind(video_move_id)
                    .execute(&mut *tx)
                    .await?;
                video_move_id.get_or_insert(entry.last_insert_rowid());
            }
            tx.commit().await?;
            moved += self.finish_moves(library_dir).await?;
        }
        Ok(moved)
    }

    /// 执行 `media_move` 中记录的改名（含上次未完成的），更新媒体文件路径。返回完成的视频数。
    async fn finish_moves(&self, library_dir: &Path) -> AppResult<usize> {
        let rows: Vec<PendingMove> = sqlx::query_as(
            "SELECT mm.id, mm.media_file_id, mm.old_path, mm.new_path, mm.video_move_id, COALESCE(m.trash_pending, 0) AS trash_pending
             FROM media_move mm LEFT JOIN media_file m ON m.id = mm.media_file_id ORDER BY mm.id",
        )
        .fetch_all(self.db)
        .await?;
        let mut moved = 0;
        let mut old_dirs = Vec::new();
        let mut skipped = HashSet::new();
        for PendingMove {
            id: row,
            media_file_id: media,
            old_path: old,
            new_path: new,
            video_move_id,
            trash_pending,
        } in rows
        {
            if video_move_id.is_some_and(|id| skipped.contains(&id)) {
                continue;
            }
            let (from, to) = (PathBuf::from(&old), PathBuf::from(&new));
            if let Some(dir) = from.parent().map(Path::to_path_buf).filter(|d| !old_dirs.contains(d)) {
                old_dirs.push(dir);
            }
            let lib = library_dir.to_path_buf();
            // 保持路径占用检查与数据库回写在同一写事务内。改名日志已先独立提交。
            let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
            let occupied: Option<(i64, bool)> = match media {
                Some(m) => {
                    sqlx::query_as("SELECT id, deleted FROM media_file WHERE path = ? AND id <> ?")
                        .bind(&new)
                        .bind(m)
                        .fetch_optional(&mut *tx)
                        .await?
                }
                None => None,
            };
            let active_destination = occupied.is_some_and(|(_, deleted)| !deleted);
            let done = tokio::task::spawn_blocking(move || -> std::io::Result<MoveResult> {
                if !inside_library(&lib, &from) || !inside_library(&lib, &to) {
                    return Ok(MoveResult::Rejected);
                }
                if media.is_some() && (trash_pending || staged_trash_file(&from)?.is_some()) {
                    return Ok(MoveResult::TrashPending);
                }
                let (from, to) = (long_path(&from), long_path(&to));
                Ok(match (from.exists(), to.exists()) {
                    (true, false) if !active_destination => {
                        if let Some(parent) = to.parent() {
                            std::fs::create_dir_all(parent)?;
                        }
                        std::fs::rename(&from, &to)?;
                        MoveResult::Moved
                    }
                    // 上次已改完名、记录还没更新就中断了
                    (false, true) if !active_destination => MoveResult::Moved,
                    (false, true) | (true, _) => MoveResult::Conflict,
                    (false, false) => MoveResult::Missing,
                })
            })
            .await
            .map_err(|e| AppError::Platform(e.to_string()))?;
            let completed = matches!(&done, Ok(MoveResult::Moved));
            match done {
                Ok(MoveResult::Moved) => {
                    if let Some(media) = media {
                        if let Some((retired, true)) = occupied {
                            // 此路径已属于移入的文件，旧播放记录仍按番剧与集号保留。
                            sqlx::query("UPDATE media_file SET path = ? WHERE id = ?")
                                .bind(format!("deleted:{retired}:{new}"))
                                .bind(retired)
                                .execute(&mut *tx)
                                .await?;
                        }
                        sqlx::query("UPDATE media_file SET path = ?, series_managed = 1 WHERE id = ?")
                            .bind(&new)
                            .bind(media)
                            .execute(&mut *tx)
                            .await?;
                        moved += 1;
                    }
                }
                Ok(MoveResult::Conflict) => tracing::warn!("改名目标已被其他文件占用，放弃本次改名：{old} → {new}"),
                Ok(MoveResult::Rejected) => tracing::warn!("改名路径经符号链接指向媒体库之外，已拒绝：{old} → {new}"),
                Ok(MoveResult::Missing) => tracing::warn!("改名的源文件已不存在：{old}"),
                Ok(MoveResult::TrashPending) => {
                    skipped.insert(row);
                    continue;
                }
                Err(e) => {
                    tracing::warn!("改名失败 {old}: {e}");
                    skipped.insert(row);
                    continue; // 保留计划与字幕，下次重试
                }
            }
            if !completed && media.is_some() {
                skipped.insert(row);
                sqlx::query("DELETE FROM media_move WHERE video_move_id = ?")
                    .bind(row)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query("DELETE FROM media_move WHERE id = ?").bind(row).execute(&mut *tx).await?;
            tx.commit().await?;
        }
        let lib = library_dir.to_path_buf();
        let _ = tokio::task::spawn_blocking(move || {
            for dir in old_dirs {
                remove_empty_dirs(&lib, dir);
            }
        })
        .await;
        Ok(moved)
    }

    /// 替换文件时若在「旧文件已改名备份、新文件还没就位」之间中断，正式路径会空着：
    /// 启动时把备份改回原名，保证已入库的集仍可播放。返回恢复的文件数。
    /// 新版已就位而旧版备份还在（上次回收失败，如回收目录所在卷已满）时，重试回收旧版。
    pub async fn recover_replacements(&self, library: &Path) -> AppResult<usize> {
        let rows: Vec<(String,)> = sqlx::query_as("SELECT path FROM media_file WHERE deleted = 0").fetch_all(self.db).await?;
        let library = library.to_path_buf();
        let restored = tokio::task::spawn_blocking(move || {
            let mut n = 0;
            for (path,) in rows {
                let path = PathBuf::from(path);
                let Some(ext) = super::fsutil::ext_of(&path) else { continue };
                let backup = path.with_extension(format!("{ext}.aninest-old"));
                if !long_path(&backup).exists() {
                    continue;
                }
                if !long_path(&path).exists() {
                    if std::fs::rename(long_path(&backup), long_path(&path)).is_ok() {
                        tracing::info!(file = %path.display(), "已恢复中断替换时备份的旧文件");
                        n += 1;
                    }
                } else if inside_library(&library, &backup) {
                    // 备份与正式文件是同一硬链接时（替换在改名前中断），直接删掉多余的链接即可
                    let result = if super::fsutil::same_content(&path, &backup).unwrap_or(false) {
                        std::fs::remove_file(long_path(&backup))
                    } else {
                        super::fsutil::discard_backup(&backup, &library)
                    };
                    match result {
                        Ok(()) => tracing::info!(file = %backup.display(), "已回收上次替换遗留的旧版本"),
                        Err(e) => tracing::warn!(file = %backup.display(), error = %e, "旧版本仍未能回收，保留在原目录"),
                    }
                }
            }
            n
        })
        .await
        .map_err(|e| AppError::Platform(e.to_string()))?;
        Ok(restored)
    }

    /// 某订阅已整理文件的集数整体平移（集数偏移改变后），随后由 [`Self::migrate_layout`] 改名。
    pub async fn shift_episodes(&self, subscription_id: i64, delta: i64) -> AppResult<u64> {
        if delta == 0 {
            return Ok(0);
        }
        let tasks = "SELECT id FROM download_task WHERE subscription_id = ?";
        // 媒体与任务在同一事务里平移；平移后小于 1 的集（属于前一季的绝对集数）不再算本季正片，改为特别篇，
        // 否则会和平移下来的集撞号
        let mut tx = self.db.begin().await?;
        let res = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE media_file SET episode = CASE WHEN episode - ? >= 1 THEN episode - ? ELSE NULL END
             WHERE task_id IN ({tasks}) AND episode IS NOT NULL"
        )))
        .bind(delta)
        .bind(delta)
        .bind(subscription_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE download_task SET episode = CASE WHEN episode - ? >= 1 THEN episode - ? ELSE NULL END
             WHERE subscription_id = ? AND episode IS NOT NULL",
        )
        .bind(delta)
        .bind(delta)
        .bind(subscription_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(res.rows_affected())
    }

    async fn anime_names(&self) -> AppResult<HashMap<String, Vec<LocalTitle>>> {
        let rows: Vec<(i64, String, String, Option<String>)> = sqlx::query_as("SELECT id, name, name_cn, substr(air_date, 1, 4) FROM anime")
            .fetch_all(self.db)
            .await?;
        let mut map: HashMap<String, Vec<LocalTitle>> = HashMap::new();
        for (id, name, cn, year) in rows {
            for key in [name, cn].map(|n| normalize(&sanitize_component(&n))) {
                if key.is_empty() {
                    continue;
                }
                let titles = map.entry(key).or_default();
                if titles.last().is_none_or(|title| title.id != id) {
                    titles.push(LocalTitle { id, year: year.clone() });
                }
            }
        }
        Ok(map)
    }

    /// 用同一套目录名称和年份恢复续季，包括缺少前作关系的独立续季。
    async fn series_names(&self) -> AppResult<HashMap<(String, u32), Vec<LocalTitle>>> {
        let rows: Vec<(i64, String, Option<String>, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT DISTINCT root_id, folder_title, folder_year, folder_season FROM (
                SELECT sr.root_id, {} FROM anime a JOIN anime_series sr ON sr.anime_id = a.id WHERE sr.season > 1
             )",
            super::series::FOLDER_COLUMNS,
        )))
        .fetch_all(self.db)
        .await?;
        let mut map: HashMap<(String, u32), Vec<LocalTitle>> = HashMap::new();
        for (id, title, year, season) in rows {
            let folder = Folder::from_row(title, year.as_deref(), Some(season), 0);
            let key = normalize(&sanitize_component(&folder.title));
            let candidates = map.entry((key, folder.season)).or_default();
            let year = folder.year.map(|year| year.to_string());
            if !candidates.iter().any(|candidate| candidate.id == id && candidate.year == year) {
                candidates.push(LocalTitle { id, year });
            }
        }
        Ok(map)
    }

    async fn film_names(&self) -> AppResult<HashMap<(String, String), Vec<i64>>> {
        let rows: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT a.id, COALESCE(NULLIF(sr.root_name_cn, ''), NULLIF(sr.root_name, ''), NULLIF(a.name_cn, ''), a.name), sr.film_title
             FROM anime_series sr JOIN anime a ON a.id = sr.anime_id WHERE sr.film_title IS NOT NULL",
        )
        .fetch_all(self.db)
        .await?;
        let mut films: HashMap<_, Vec<_>> = HashMap::new();
        for (id, title, film) in rows {
            let folder = super::series::film_dir(Path::new(""), &super::series::series_title(&title));
            let key = (folder.to_string_lossy().into_owned(), sanitize_component(&film));
            films.entry(key).or_default().push(id);
        }
        Ok(films)
    }
}

struct LocalTitle {
    id: i64,
    year: Option<String>,
}

fn pick_local_title(candidates: &[LocalTitle], year: Option<&str>) -> Option<i64> {
    let mut matching = candidates
        .iter()
        .filter(|title| year.is_none() || title.year.as_deref() == year || (candidates.len() == 1 && title.year.is_none()));
    let first = matching.next()?;
    matching.next().is_none().then_some(first.id)
}

#[derive(FromRow)]
struct PendingMove {
    id: i64,
    media_file_id: Option<i64>,
    old_path: String,
    new_path: String,
    video_move_id: Option<i64>,
    trash_pending: bool,
}

enum MoveResult {
    Moved,
    Conflict,
    Missing,
    TrashPending,
    Rejected,
}

pub(super) fn normalize(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// 计算一个文件（及同名外挂字幕）的标准位置：第一项为视频。已在标准位置时返回空列表，目标被占用等无法整理时返回 None。
fn plan_moves(library: &Path, old: &Path, folder: &Folder, episode: Option<i64>) -> Option<Vec<(PathBuf, PathBuf)>> {
    let ext = super::fsutil::ext_of(old)?;
    std::fs::metadata(long_path(old)).ok()?;
    let film = folder.film_path(library, &ext).filter(|_| episode == Some(1));
    let new = match episode.and_then(|e| u32::try_from(e).ok()).filter(|_| !folder.is_specials()) {
        _ if film.is_some() => film.expect("film"),
        Some(ep) => folder.episode(library, ep, &ext),
        None => {
            // 已经在本番 Specials 目录里的标准名不再改号（衍生作品与无集号的视频）
            let dir = folder.show_dir(library).join("Specials");
            if old.parent() == Some(dir.as_path()) && old.file_stem().is_some_and(|s| s.to_string_lossy().contains(" - S00E")) {
                return Some(Vec::new());
            }
            special_path(library, &folder.title, folder.year, &ext, old)
        }
    };
    if new == old {
        return Some(Vec::new());
    }
    if new.exists() {
        tracing::warn!("目标已存在，跳过整理：{}", new.display());
        return None;
    }
    let old_stem = old.file_stem()?.to_string_lossy().into_owned();
    let mut moves = vec![(old.to_path_buf(), new.clone())];
    let mut used: Vec<PathBuf> = Vec::new();
    let subtitles = std::fs::read_dir(long_path(old.parent()?)).ok()?;
    for sub in subtitles.flatten().map(|e| old.with_file_name(e.file_name())) {
        let name = sub.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !is_subtitle(&sub) || !name.starts_with(&format!("{old_stem}.")) {
            continue;
        }
        let Some(sub_ext) = super::fsutil::ext_of(&sub) else { continue };
        let mut dst = subtitle_path(&new, subtitle_lang(&name[old_stem.len()..]), &sub_ext);
        let mut n = 2;
        while used.contains(&dst) || dst.exists() {
            let stem = dst.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            dst = new.with_file_name(format!("{stem}.{n}.{sub_ext}"));
            n += 1;
        }
        used.push(dst.clone());
        moves.push((sub, dst));
    }
    Some(moves)
}

/// 已是标准结构：`Season NN/<番名> - SxxEyy.ext`（正片）或 `Specials/<番名> - S00Eyy.ext`（特别篇）
fn is_standard_layout(path: &Path) -> bool {
    let dir = path
        .parent()
        .and_then(|d| d.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if is_film_layout(path) {
        return true;
    }
    match standard_episode(&stem) {
        Some((0, _)) => dir == "Specials",
        Some(_) => dir.strip_prefix("Season ").is_some_and(|s| s.trim().parse::<u32>().is_ok()),
        None => false,
    }
}

/// 剧场版的标准结构：`<剧名> 剧场版/<片名> (<年份>)/<片名> (<年份>).mkv`（视频与所在目录同名）
fn is_film_layout(path: &Path) -> bool {
    film_key(path).is_some()
}

#[derive(PartialEq, Eq)]
enum MatchGroup {
    Film(String, String),
    Season(u32),
}

fn match_group(path: &Path) -> MatchGroup {
    match film_key(path) {
        Some((series, film)) => MatchGroup::Film(series, film),
        None => MatchGroup::Season(season_of(path)),
    }
}

pub(super) fn film_key(path: &Path) -> Option<(String, String)> {
    let dir = path.parent()?;
    let name = dir.file_name()?.to_str()?;
    let series = dir.parent()?.file_name()?.to_str()?;
    (dir.file_name() == path.file_stem() && series.ends_with(" 剧场版")).then(|| (series.to_owned(), name.to_owned()))
}

/// 原路径中的季数：`Season 02/…` 或文件名 `… - S02E05`，否则为第 1 季
fn season_of(path: &Path) -> u32 {
    let from_dir = path
        .parent()
        .and_then(|d| d.file_name())
        .and_then(|n| n.to_string_lossy().strip_prefix("Season ").and_then(|s| s.trim().parse().ok()));
    let from_name = || {
        let stem = path.file_stem()?.to_string_lossy().into_owned();
        standard_episode(&stem).and_then(|(s, _)| u32::try_from(s).ok())
    };
    from_dir.or_else(from_name).filter(|s| *s > 0).unwrap_or(1)
}

/// 自下而上清理空目录，止于媒体库根
fn remove_empty_dirs(library: &Path, mut dir: PathBuf) {
    while dir.starts_with(library) && dir != library {
        super::sidecar::clear_if_alone(&long_path(&dir));
        if std::fs::remove_dir(long_path(&dir)).is_err() || !dir.pop() {
            break;
        }
    }
}

/// 根据相对路径识别番剧名与集数：
/// - 标准结构 `番剧 (2026)/Season 01/番剧 - S01E08.mkv`（S00 为特别篇，集数为空）
/// - 旧结构 `番剧/Season 01/Episode 08.mkv`
/// - 其他：取第一层目录（或文件名）为番剧名，集数由文件名解析
#[cfg(test)]
fn identify(rel: &Path) -> (String, Option<i64>) {
    identify_in(rel, "")
}

/// 同 [`identify`]；`root_name` 是扫描的根目录名：直接导入一部番剧的目录时，第一层是 `Season 01`，番名取根目录名
fn identify_in(rel: &Path, root_name: &str) -> (String, Option<i64>) {
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let file = parts.last().cloned().unwrap_or_default();
    let stem = Path::new(&file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let standard = standard_episode(&stem);
    let episode = match standard {
        Some((season, ep)) => (season > 0).then_some(ep),
        None => stem
            .strip_prefix("Episode ")
            .and_then(|n| n.trim().parse::<i64>().ok())
            .or_else(|| parse_title(&stem).episode.map(i64::from)),
    };
    if let Some((_, film)) = film_key(rel) {
        return (strip_year(&film).to_owned(), episode);
    }
    if parts.len() >= 2 && season_dir(&parts[0]) && !root_name.trim().is_empty() {
        return (strip_year(root_name).to_owned(), episode);
    }
    if parts.len() >= 2 {
        let dir = strip_year(&parts[0]);
        // 标准结构的目录就是番剧名，不再当作资源名解析
        if standard.is_some() || parts.get(1).is_some_and(|p| p.starts_with("Season ") || p == "Specials") {
            return (dir.to_owned(), episode);
        }
        let title = parse_title(dir).title.unwrap_or_else(|| dir.to_owned());
        return (title, episode);
    }
    let title = parse_title(&stem).title.unwrap_or(stem);
    (title, episode)
}

/// 解析标准文件名末尾的 `SxxEyy`
fn standard_episode(stem: &str) -> Option<(i64, i64)> {
    let tail = stem.rsplit(" - ").next()?;
    let rest = tail.strip_prefix('S')?;
    let (s, e) = rest.split_once('E')?;
    Some((s.parse().ok()?, e.parse().ok()?))
}

/// 去掉目录名末尾的「 (2026)」
fn season_dir(name: &str) -> bool {
    name.starts_with("Season ") || name == "Specials"
}

fn strip_year(name: &str) -> &str {
    split_year(name).0
}

pub(super) fn split_year(name: &str) -> (&str, Option<&str>) {
    let name = name.trim();
    if let Some((title, year)) = name.strip_suffix(')').and_then(|n| n.rsplit_once(" ("))
        && year.len() == 4
        && year.bytes().all(|b| b.is_ascii_digit())
    {
        return (title.trim_end(), Some(year));
    }
    (name, None)
}

pub(super) fn title_without_season_group(title: &str) -> &str {
    match title.rsplit_once(" / Season ") {
        Some((name, season)) if season.parse::<u32>().is_ok_and(|n| n > 1) => name,
        _ => title,
    }
}

/// 递归查找视频文件，跳过未完成下载与临时文件。返回 (绝对路径, 大小, 相对路径)。
fn walk_videos(root: &Path, max_depth: usize) -> Vec<(PathBuf, u64, PathBuf)> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue; // 不跟随符号链接，防止逃出目录
            }
            if ft.is_dir() {
                if depth < max_depth && !e.file_name().to_string_lossy().starts_with('.') {
                    stack.push((path, depth + 1));
                }
            } else if is_video(&path) {
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                if size > 0 {
                    let rel = path.strip_prefix(root).map(Path::to_path_buf).unwrap_or_else(|_| path.clone());
                    out.push((path, size, rel));
                }
            }
        }
    }
    out.sort();
    out
}

/// 删除视频及同名外挂字幕（`名称.ass`、`名称.zh-Hans.ass` 等）
fn remove_with_subtitles(file: &Path) -> std::io::Result<()> {
    if let (Some(dir), Some(stem)) = (file.parent(), file.file_stem().map(|s| s.to_string_lossy().into_owned())) {
        let siblings = std::fs::read_dir(long_path(dir))?.collect::<Result<Vec<_>, _>>()?;
        let related: Vec<_> = siblings
            .iter()
            .filter_map(|e| {
                let path = e.path();
                if path != file && is_video(&path) {
                    path.file_stem().map(|name| format!("{}.", name.to_string_lossy()))
                } else {
                    None
                }
            })
            .collect();
        let prefix = format!("{stem}.");
        for e in siblings {
            let path = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            if is_subtitle(&path) && e.file_type()?.is_file() && name.starts_with(&prefix) && !related.iter().any(|other| name.starts_with(other)) {
                std::fs::remove_file(long_path(&path))?;
            }
        }
    }
    std::fs::remove_file(long_path(file))
}

/// 检查目录是否可写（用于取消追番前预检能否删除目录内文件）
fn dir_writable(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(cstr) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
            return false;
        };
        unsafe { libc::access(cstr.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(long_path(dir)).map(|m| !m.permissions().readonly()).unwrap_or(false)
    }
}

fn format_delete_failures(failed: &[String]) -> String {
    let preview = failed.iter().take(3).cloned().collect::<Vec<_>>().join("；");
    let more = if failed.len() > 3 {
        format!(" 等共 {} 个文件", failed.len())
    } else {
        String::new()
    };
    format!("无法删除媒体库文件：{preview}{more}。请检查目录写权限或 Docker 的 PUID/PGID 配置")
}

/// 向上删除空目录，直到媒体库根目录（不含）
fn prune_empty_dirs(mut dir: Option<&Path>, root: &Path) {
    while let Some(d) = dir {
        if d != root && d.starts_with(root) {
            super::sidecar::clear_if_alone(&long_path(d));
        }
        if d == root || !d.starts_with(root) || std::fs::remove_dir(long_path(d)).is_err() {
            break;
        }
        dir = d.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database;

    #[tokio::test]
    async fn startup_recovers_or_retires_replacement_backups() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        let lib = tmp.path().join("Anime/甲");
        std::fs::create_dir_all(&lib).expect("dir");
        let (interrupted, replaced, linked) = (lib.join("01.mkv"), lib.join("02.mkv"), lib.join("03.mkv"));
        // 01：旧版已改名备份、新版没就位；02：新版就位、旧版回收失败；03：备份是正式文件的硬链接
        std::fs::write(lib.join("01.mkv.aninest-old"), b"old-1").expect("w");
        std::fs::write(&replaced, b"new-2").expect("w");
        std::fs::write(lib.join("02.mkv.aninest-old"), b"old-two").expect("w");
        std::fs::write(&linked, b"same-3").expect("w");
        std::fs::hard_link(&linked, lib.join("03.mkv.aninest-old")).expect("link");
        for path in [&interrupted, &replaced, &linked] {
            sqlx::query("INSERT INTO media_file (title, path, size, source) VALUES ('t', ?, 1, 'download')")
                .bind(path.to_string_lossy())
                .execute(&db)
                .await
                .expect("f");
        }
        let restored = Library { db: &db }.recover_replacements(tmp.path()).await.expect("recover");
        assert_eq!(restored, 1);
        assert_eq!(std::fs::read(&interrupted).expect("r"), b"old-1");
        assert_eq!(std::fs::read(&replaced).expect("r"), b"new-2");
        assert_eq!(std::fs::read(&linked).expect("r"), b"same-3");
        for n in ["01", "02", "03"] {
            assert!(!lib.join(format!("{n}.mkv.aninest-old")).exists(), "{n} 的备份已处理");
        }
    }

    #[tokio::test]
    async fn deleting_anime_removes_its_folder_only() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        for (id, name) in [(1, "甲"), (2, "乙"), (3, "乙 第二季")] {
            sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (?, ?, ?)")
                .bind(id)
                .bind(name)
                .bind(name)
                .execute(&db)
                .await
                .expect("a");
        }
        let lib = tmp.path().join("Anime");
        let outside = tmp.path().join("我的收藏/甲 - 03.mkv");
        let files = [
            (1, lib.join("甲 (2026)/Season 01/甲 - S01E01.mkv")),
            (1, lib.join("甲 (2026)/Season 01/甲 - S01E02.mkv")),
            (1, outside.clone()),
            (2, lib.join("乙 (2025)/Season 01/乙 - S01E01.mkv")),
            (3, lib.join("乙 (2025)/Season 02/乙 - S02E01.mkv")),
        ];
        for (anime, path) in &files {
            std::fs::create_dir_all(path.parent().expect("p")).expect("dir");
            std::fs::write(path, b"x").expect("w");
            sqlx::query("INSERT INTO media_file (anime_id, title, path, size, source) VALUES (?, 't', ?, 1, 'download')")
                .bind(anime)
                .bind(path.to_string_lossy())
                .execute(&db)
                .await
                .expect("f");
        }
        std::fs::write(lib.join("甲 (2026)/poster.jpg"), b"x").expect("w");
        std::fs::write(lib.join("乙 (2025)/Season 02/乙 - S02E01.zh-Hans.ass"), b"x").expect("w");
        let untracked = lib.join("甲 (2026)/Other show.mkv");
        std::fs::write(&untracked, b"personal").expect("untracked");
        let l = Library { db: &db };

        // 只清理有明确归属的文件；未登记文件、用户海报和库外文件都保留。
        l.delete_anime(1, &lib).await.expect("delete");
        assert!(!files[0].1.exists());
        assert!(lib.join("甲 (2026)/poster.jpg").exists());
        assert!(outside.exists());
        assert_eq!(std::fs::read(&untracked).unwrap(), b"personal");
        // 续作与前作共用系列目录：只删续作自己的视频、字幕与空季目录
        l.delete_anime(3, &lib).await.expect("delete");
        assert!(!lib.join("乙 (2025)/Season 02").exists());
        assert!(lib.join("乙 (2025)/Season 01/乙 - S01E01.mkv").exists());
        let left: Vec<(i64,)> = sqlx::query_as("SELECT anime_id FROM media_file").fetch_all(&db).await.expect("rows");
        assert_eq!(left, vec![(2,)]);
    }

    #[test]
    fn identifies_structure() {
        assert_eq!(
            identify(Path::new("学生会也有洞！/Season 01/Episode 08.mkv")),
            ("学生会也有洞！".into(), Some(8))
        );
        assert_eq!(identify(Path::new("某番/[LoliHouse] 某番 - 03 [1080p].mkv")), ("某番".into(), Some(3)));
        assert_eq!(identify(Path::new("[ANi] 单文件 - 05 [1080P].mp4")), ("单文件".into(), Some(5)));
        assert_eq!(
            identify(Path::new("[Group] 某番 [01-12][1080p]/[Group] 某番 - 02 [1080p].mkv")),
            ("某番".into(), Some(2))
        );
        assert_eq!(identify(Path::new("某番 (2026)/Season 01/某番 - S01E08.mkv")), ("某番".into(), Some(8)));
        assert_eq!(identify(Path::new("某番 (2026)/Specials/某番 - S00E01.mkv")), ("某番".into(), None));
        assert_eq!(identify(Path::new("86 (2021)/Season 01/86 - S01E03.mp4")), ("86".into(), Some(3)));
        // 直接导入一部番的目录
        assert_eq!(identify_in(Path::new("Season 01/番剧 - S01E01.mkv"), "番剧 (2026)"), ("番剧".into(), Some(1)));
    }

    #[tokio::test]
    async fn progress_and_next_episode() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        let l = Library { db: &db };
        for ep in [1, 2, 4] {
            let p = tmp.path().join(format!("Episode {ep:02}.mkv"));
            std::fs::write(&p, b"x").expect("w");
            l.register(None, "番", Some(ep), &p, 1, "scan", None).await.expect("reg");
        }
        let files = l.files_of(None, "番").await.expect("files");
        let (e1, e2) = (files[0].id, files[1].id);
        assert_eq!(l.next_episode(e1).await.expect("next").map(|f| f.episode), Some(Some(2)));
        assert_eq!(l.next_episode(e2).await.expect("next").map(|f| f.episode), Some(Some(4)), "跳过缺失的集数");

        l.save_progress(e1, 300.0, Some(1400.0), false).await.expect("save");
        let f = l.file(e1).await.expect("file");
        assert_eq!(f.finished, Some(false));
        assert!(f.played_at.is_some(), "记录最近播放时间");
        l.save_progress(e1, 1350.0, Some(1400.0), false).await.expect("save");
        let f = l.file(e1).await.expect("file");
        assert_eq!(f.finished, Some(true));
    }

    #[tokio::test]
    async fn entries_put_recently_played_first() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        let l = Library { db: &db };
        for (title, added) in [
            ("旧番", "2026-11-01 00:00:00"),
            ("新番", "2026-12-04 00:00:00"),
            ("在看", "2026-11-15 00:00:00"),
        ] {
            let p = tmp.path().join(format!("{title}.mkv"));
            std::fs::write(&p, b"x").expect("w");
            l.register(None, title, Some(1), &p, 1, "scan", None).await.expect("reg");
            sqlx::query("UPDATE media_file SET added_at = ? WHERE title = ?")
                .bind(added)
                .bind(title)
                .execute(&db)
                .await
                .expect("u");
        }
        let old = l.files_of(None, "旧番").await.expect("files")[0].id;
        let watching = l.files_of(None, "在看").await.expect("files")[0].id;
        l.save_progress(old, 300.0, Some(1400.0), false).await.expect("save");
        sqlx::query("UPDATE playback_history SET updated_at = '2026-11-02 00:00:00'")
            .execute(&db)
            .await
            .expect("u");
        l.save_progress(watching, 300.0, Some(1400.0), false).await.expect("save");
        let order: Vec<String> = l.entries().await.expect("entries").into_iter().map(|e| e.title).collect();
        // 播放过的按最近播放在前，没播过的（即使最新入库）排在后面
        assert_eq!(order, ["在看", "旧番", "新番"]);
    }

    #[tokio::test]
    async fn deleting_watched_file_keeps_history() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番')")
            .execute(&db)
            .await
            .expect("anime");
        let l = Library { db: &db };
        let lib_dir = tmp.path().join("lib");
        std::fs::create_dir_all(&lib_dir).expect("mkdir");
        let mut ids = Vec::new();
        for ep in 1..=3 {
            let p = lib_dir.join(format!("{ep}.mkv"));
            std::fs::write(&p, b"x").expect("w");
            l.register(Some(1), "番", Some(ep), &p, 1, "download", None).await.expect("reg");
            ids.push(l.files_of(Some(1), "").await.expect("files").last().expect("f").id);
        }
        l.set_watched(&ids[..2], true, false).await.expect("mark");
        let e = &l.entries().await.expect("entries")[0];
        assert_eq!((e.episodes, e.watched, e.unwatched), (3, 2, 1));

        // 删掉看完的第 1 集：集数与已看数不倒退，列表里不再出现
        l.delete_file(ids[0], &lib_dir, false).await.expect("delete");
        let e = &l.entries().await.expect("entries")[0];
        assert_eq!((e.episodes, e.watched, e.unwatched), (3, 2, 1));
        assert_eq!(l.files_of(Some(1), "").await.expect("files").len(), 2);
        // 没看过的直接删除记录
        l.delete_file(ids[2], &lib_dir, false).await.expect("delete");
        assert_eq!(l.entries().await.expect("entries")[0].episodes, 2);

        // 同一集换个路径重新入库：接上「已看」
        let again = lib_dir.join("1-v2.mkv");
        std::fs::write(&again, b"x").expect("w");
        l.register(Some(1), "番", Some(1), &again, 1, "download", None).await.expect("reg");
        let files = l.files_of(Some(1), "").await.expect("files");
        let ep1 = files.iter().find(|f| f.episode == Some(1)).expect("ep1");
        assert_eq!(ep1.finished, Some(true));
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_file WHERE deleted = 1")
            .fetch_one(&db)
            .await
            .expect("count");
        assert_eq!(rows, 0, "接上记录后旧的已删除记录清掉");

        // 标记未看清除记录
        l.set_watched(&[ep1.id], false, false).await.expect("unmark");
        assert_eq!(l.file(ep1.id).await.expect("file").finished, None);
    }

    #[tokio::test]
    async fn entries_count_new_episodes_since_last_watch() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        let l = Library { db: &db };
        for ep in 1..=3 {
            let p = tmp.path().join(format!("{ep}.mkv"));
            std::fs::write(&p, b"x").expect("w");
            l.register(None, "番", Some(ep), &p, 1, "scan", None).await.expect("reg");
        }
        assert_eq!(l.entries().await.expect("entries")[0].new_episodes, 0, "没看过的番不算新集");
        let files = l.files_of(None, "番").await.expect("files");
        sqlx::query("UPDATE media_file SET added_at = '2026-11-01 00:00:00' WHERE episode < 3")
            .execute(&db)
            .await
            .expect("u");
        sqlx::query("UPDATE media_file SET added_at = '2026-11-10 00:00:00' WHERE episode = 3")
            .execute(&db)
            .await
            .expect("u");
        l.save_progress(files[1].id, 1400.0, Some(1400.0), true).await.expect("save");
        sqlx::query("UPDATE playback_history SET updated_at = '2026-11-05 00:00:00'")
            .execute(&db)
            .await
            .expect("u");
        let e = &l.entries().await.expect("entries")[0];
        assert_eq!((e.new_episodes, e.unwatched), (1, 2), "上次观看后入库的第 3 集是新集");
        assert_eq!((e.last_episode, e.last_finished), (Some(2), Some(true)), "最近播放的是看完的第 2 集");
    }

    #[tokio::test]
    async fn auto_match_assigns_only_what_it_can_place() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        let l = Library { db: &db };
        let root = tmp.path().join("导入");
        for (rel, ep) in [("番/Season 01/番 - S01E01.mkv", 1), ("番/Season 02/番 - S02E01.mkv", 1)] {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).expect("dir");
            std::fs::write(&p, b"x").expect("w");
            l.register(None, "番", Some(ep), &p, 1, "import", None).await.expect("reg");
        }
        let outside = tmp.path().join("别处.mkv");
        std::fs::write(&outside, b"x").expect("w");
        l.register(None, "别处", Some(1), &outside, 1, "scan", None).await.expect("reg");
        let titles: Vec<String> = l.unmatched_under(&root).await.expect("titles").into_iter().map(|(t, _)| t).collect();
        assert_eq!(titles, ["番"], "只看导入目录下的文件");
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (9, 'n', '番')")
            .execute(&db)
            .await
            .expect("anime");
        assert_eq!(l.assign_title(&root, "番", 9).await.expect("assign"), [9], "第二季找不到对应条目时不算进第一季");
        assert!(l.has_files(9).await.expect("has"));
        assert!(!l.has_files(10).await.expect("has"));
        assert_eq!(l.unmatched_under(&root).await.expect("titles").len(), 1);
    }

    #[tokio::test]
    async fn previous_episode_and_manual_match() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        let l = Library { db: &db };
        for ep in [1, 2, 4] {
            let p = tmp.path().join(format!("Episode {ep:02}.mkv"));
            std::fs::write(&p, b"x").expect("w");
            l.register(None, "番", Some(ep), &p, 1, "scan", None).await.expect("reg");
        }
        let files = l.files_of(None, "番").await.expect("files");
        let prev = |id| l.adjacent_episode(id, false);
        assert_eq!(prev(files[2].id).await.expect("prev").map(|f| f.episode), Some(Some(2)));
        assert_eq!(prev(files[0].id).await.expect("prev").map(|f| f.id), None, "第一集没有上一集");

        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (7, 'n', '正式名')")
            .execute(&db)
            .await
            .expect("anime");
        crate::library::progress::save(&db, 7, &crate::library::progress::EpisodeKey::main(1), 164., Some(1000.), false, 1)
            .await
            .unwrap();
        assert_eq!(l.match_title("番", 7).await.expect("match"), 3);
        assert_eq!(l.file(files[0].id).await.unwrap().position, Some(164.));
        assert!(l.files_of(None, "番").await.expect("files").is_empty());
        assert_eq!(l.files_of(Some(7), "").await.expect("files").len(), 3);
        assert_eq!(l.entries().await.expect("entries")[0].title, "正式名");
    }

    #[tokio::test]
    async fn next_episode_crosses_seasons_and_rewatch_resumes() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        let l = Library { db: &db };
        let mut ids = Vec::new();
        for (season, ep) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
            let p = tmp.path().join(format!("番 (2026)/Season {season:02}/番 - S{season:02}E{ep:02}.mkv"));
            std::fs::create_dir_all(p.parent().expect("p")).expect("mkdir");
            std::fs::write(&p, b"x").expect("w");
            l.register(None, "番", Some(ep), &p, 1, "scan", None).await.expect("reg");
            ids.push(
                sqlx::query_as::<_, (i64,)>("SELECT id FROM media_file WHERE path = ?")
                    .bind(p.to_string_lossy().as_ref())
                    .fetch_one(&db)
                    .await
                    .expect("id")
                    .0,
            );
        }
        let next = |id| l.next_episode(id);
        assert_eq!(next(ids[1]).await.expect("n").map(|f| f.id), Some(ids[2]), "第一季末集接第二季第 1 集");
        assert_eq!(next(ids[2]).await.expect("n").map(|f| f.id), Some(ids[3]), "不跳回上一季");
        // 看完后重看中途关闭：保留看完标记，记下重看的位置
        l.save_progress(ids[0], 1400.0, Some(1400.0), true).await.expect("done");
        l.save_progress(ids[0], 200.0, Some(1400.0), false).await.expect("rewatch");
        let f = l.file(ids[0]).await.expect("file");
        assert_eq!((f.finished, f.position), (Some(true), Some(200.0)));
    }

    #[tokio::test]
    async fn layout_move_preserves_history_behind_a_deleted_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("audit.sqlite")).await.unwrap();
        let lib = tmp.path().join("media");
        std::fs::create_dir_all(&lib).unwrap();
        sqlx::query("INSERT INTO anime (id,name) VALUES(1,'Audit')").execute(&db).await.unwrap();
        let library = Library { db: &db };
        let old = lib.join("original.mkv");
        let target = super::super::series::Folder::from_row("Audit".into(), None, None, 0).episode(&lib, 1, "mkv");
        std::fs::write(&old, b"valid film").unwrap();
        library.register(Some(1), "Audit", Some(1), &old, 10, "download", None).await.unwrap();
        library.register(Some(1), "Audit", Some(2), &target, 10, "download", None).await.unwrap();
        let target_record: i64 = sqlx::query_scalar("SELECT id FROM media_file WHERE episode=2").fetch_one(&db).await.unwrap();
        library.set_watched(&[target_record], true, false).await.unwrap();
        library.forget(target_record).await.unwrap();
        assert_eq!(library.migrate_layout(&lib).await.unwrap(), 1);
        assert!(!old.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"valid film");
        let listed = library.files_of(Some(1), "").await.unwrap();
        assert_eq!(listed[0].path, target.to_string_lossy());
        assert_eq!(library.file(target_record).await.unwrap().finished, Some(true));
        assert_eq!(library.migrate_layout(&lib).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn interrupted_move_with_occupied_target_is_not_treated_as_done() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        let l = Library { db: &db };
        let lib = tmp.path().join("lib");
        std::fs::create_dir_all(&lib).expect("mkdir");
        let (a, b) = (lib.join("a.mkv"), lib.join("b.mkv"));
        std::fs::write(&a, b"a").expect("w");
        std::fs::write(&b, b"b").expect("w");
        l.register(None, "番", Some(1), &a, 1, "download", None).await.expect("a");
        l.register(None, "番", Some(2), &b, 1, "download", None).await.expect("b");
        let id_b: (i64,) = sqlx::query_as("SELECT id FROM media_file WHERE path = ?")
            .bind(b.to_string_lossy().as_ref())
            .fetch_one(&db)
            .await
            .expect("id");
        l.save_progress(id_b.0, 300.0, Some(1400.0), false).await.expect("progress");
        let id_a: (i64,) = sqlx::query_as("SELECT id FROM media_file WHERE path = ?")
            .bind(a.to_string_lossy().as_ref())
            .fetch_one(&db)
            .await
            .expect("id");
        sqlx::query("INSERT INTO media_move (media_file_id, old_path, new_path) VALUES (?, ?, ?)")
            .bind(id_a.0)
            .bind(a.to_string_lossy().as_ref())
            .bind(b.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .expect("plan");
        l.finish_moves(&lib).await.expect("finish");
        assert_eq!(std::fs::read(&b).expect("b"), b"b", "目标文件不动");
        assert_eq!(l.file(id_b.0).await.expect("b").position, Some(300.0), "目标的播放历史保留");
        assert_eq!(l.file(id_a.0).await.expect("a").path, a.to_string_lossy());
    }

    #[tokio::test]
    async fn shifting_offset_never_duplicates_episodes() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (1, 'n', '番')")
            .execute(&db)
            .await
            .expect("a");
        sqlx::query("INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, 'k')")
            .execute(&db)
            .await
            .expect("s");
        let l = Library { db: &db };
        for ep in [1, 2] {
            sqlx::query(
                "INSERT INTO download_task (id, subscription_id, anime_id, episode, title, torrent_url, tag, save_path) VALUES (?, 1, 1, ?, 't', 'x', ?, '/d')",
            )
            .bind(ep)
            .bind(ep)
            .bind(format!("t{ep}"))
            .execute(&db)
            .await
            .expect("t");
            let p = tmp.path().join(format!("{ep}.mkv"));
            std::fs::write(&p, b"x").expect("w");
            l.register(Some(1), "番", Some(ep), &p, 1, "download", Some(ep)).await.expect("reg");
        }
        l.shift_episodes(1, 1).await.expect("shift");
        let eps: Vec<(Option<i64>,)> = sqlx::query_as("SELECT episode FROM media_file ORDER BY id").fetch_all(&db).await.expect("q");
        assert_eq!(eps, vec![(None,), (Some(1),)]);
    }

    #[tokio::test]
    async fn scan_registers_matches_and_detects_missing() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (1, '生徒会にも穴はある！', '学生会也有洞！')")
            .execute(&db)
            .await
            .expect("anime");
        let lib = tmp.path().join("lib");
        let ep = lib.join("学生会也有洞！/Season 01/Episode 08.mkv");
        std::fs::create_dir_all(ep.parent().expect("p")).expect("mkdir");
        std::fs::write(&ep, b"x").expect("w");
        std::fs::write(lib.join("学生会也有洞！/Season 01/Episode 09.mkv.!qB"), b"x").expect("w");
        std::fs::create_dir_all(lib.join("Other")).expect("mkdir");
        std::fs::write(lib.join("Other/[G] Other - 02 [1080p].mp4"), b"yy").expect("w");

        let l = Library { db: &db };
        let r = l.scan(&lib, "scan").await.expect("scan");
        assert_eq!(r.added, 2);
        assert_eq!(l.scan(&lib, "scan").await.expect("rescan").added, 0, "幂等");

        let entries = l.entries().await.expect("entries");
        let matched = entries.iter().find(|e| e.anime_id == Some(1)).expect("matched");
        assert_eq!(matched.title, "学生会也有洞！");
        assert_eq!(l.files_of(Some(1), "").await.expect("files")[0].episode, Some(8));
        assert!(entries.iter().any(|e| e.anime_id.is_none() && e.title == "Other"));

        std::fs::remove_file(&ep).expect("rm");
        assert_eq!(l.check_integrity().await.expect("check"), 1);
        assert_eq!(l.check_integrity().await.expect("check"), 0, "一直缺失的不重复计数");
        assert!(l.entries().await.expect("entries").iter().all(|e| e.anime_id != Some(1)));
    }

    #[tokio::test]
    async fn migrates_old_layout() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        sqlx::query("INSERT INTO anime (id, name, name_cn, air_date) VALUES (1, 'Ana', '学生会也有洞！', '2026-01-05')")
            .execute(&db)
            .await
            .expect("anime");
        let lib = tmp.path().join("lib");
        let old_dir = lib.join("学生会也有洞！/Season 01");
        let s2 = lib.join("学生会也有洞！/Season 02");
        std::fs::create_dir_all(&old_dir).expect("mkdir");
        std::fs::create_dir_all(&s2).expect("mkdir");
        std::fs::write(old_dir.join("Episode 08.mkv"), b"x").expect("w");
        std::fs::write(old_dir.join("Episode 08.sc.ass"), b"s").expect("w");
        std::fs::write(old_dir.join("Episode 08.tc.ass"), b"t").expect("w");
        std::fs::write(s2.join("Episode 03.mkv"), b"z").expect("w");
        // 用户自己放进媒体库、经扫描登记的文件
        let mine = lib.join("学生会也有洞！/我的收藏 09.mkv");
        std::fs::write(&mine, b"y").expect("w");

        let l = Library { db: &db };
        for (path, ep) in [(old_dir.join("Episode 08.mkv"), 8), (s2.join("Episode 03.mkv"), 3)] {
            l.register(Some(1), "学生会也有洞！", Some(ep), &path, 1, "download", None).await.expect("reg");
        }
        l.scan(&lib, "scan").await.expect("scan");
        assert_eq!(l.migrate_layout(&lib).await.expect("migrate"), 2);
        let show = lib.join("学生会也有洞！ (2026)");
        assert!(show.join("Season 01/学生会也有洞！ - S01E08.mkv").exists());
        assert!(show.join("Season 01/学生会也有洞！ - S01E08.zh-Hans.ass").exists());
        assert!(show.join("Season 01/学生会也有洞！ - S01E08.zh-Hant.ass").exists());
        assert!(show.join("Season 02/学生会也有洞！ - S02E03.mkv").exists(), "保留原季数");
        assert!(mine.exists(), "用户自有文件不动");
        assert!(!old_dir.exists() && !s2.exists(), "空的旧目录已清理");
        let f = &l.files_of(Some(1), "").await.expect("files");
        assert!(f.iter().any(|m| m.path.ends_with("学生会也有洞！ - S01E08.mkv")));
        assert_eq!(l.migrate_layout(&lib).await.expect("again"), 0, "幂等");

        // 中断恢复：改名计划已记录但文件尚未移动
        // 逐段拼接：库里存的路径用本机分隔符，Windows 上混用 `/` 会查不到
        let cur = show.join("Season 01").join("学生会也有洞！ - S01E08.mkv");
        let next = show.join("Season 01").join("学生会也有洞！ - S01E09.mkv");
        let (id,): (i64,) = sqlx::query_as("SELECT id FROM media_file WHERE path = ?")
            .bind(cur.to_string_lossy().as_ref())
            .fetch_one(&db)
            .await
            .expect("id");
        sqlx::query("INSERT INTO media_move (media_file_id, old_path, new_path) VALUES (?, ?, ?)")
            .bind(id)
            .bind(cur.to_string_lossy().as_ref())
            .bind(next.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .expect("plan");
        sqlx::query("UPDATE media_file SET episode = 9 WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .expect("ep");
        assert_eq!(l.migrate_layout(&lib).await.expect("resume"), 1);
        assert!(next.exists() && !cur.exists());
        assert_eq!(l.file(id).await.expect("file").path, next.to_string_lossy());
    }

    #[tokio::test]
    async fn shifting_episodes_renames_files() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (1, 'A', '续作')")
            .execute(&db)
            .await
            .expect("a");
        sqlx::query("INSERT INTO subscription (id, anime_id, keyword) VALUES (1, 1, 'k')")
            .execute(&db)
            .await
            .expect("s");
        sqlx::query("INSERT INTO download_task (id, subscription_id, anime_id, episode, title, torrent_url, tag, save_path) VALUES (1, 1, 1, 13, 't', 'magnet:', 'x', '/d')")
            .execute(&db)
            .await
            .expect("t");
        let lib = tmp.path().join("lib");
        let old = crate::library::fsutil::episode_path(&lib, "续作", None, 1, 13, "mkv");
        std::fs::create_dir_all(old.parent().expect("p")).expect("mkdir");
        std::fs::write(&old, b"x").expect("w");
        let l = Library { db: &db };
        l.register(Some(1), "续作", Some(13), &old, 1, "download", Some(1)).await.expect("reg");
        assert_eq!(l.shift_episodes(1, 12).await.expect("shift"), 1);
        assert_eq!(l.migrate_layout(&lib).await.expect("migrate"), 1);
        assert!(crate::library::fsutil::episode_path(&lib, "续作", None, 1, 1, "mkv").exists());
    }

    #[tokio::test]
    async fn sequels_move_into_series_folder_without_season_in_name() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        sqlx::query(
            "INSERT INTO anime (id, name, name_cn, air_date) VALUES (1, 'A', '进击的巨人', '2013-04-06'), (2, 'A2', '进击的巨人 第二季', '2017-04-01'),
             (3, 'B2', '其他番 第二季', '2022-01-01')",
        )
        .execute(&db)
        .await
        .expect("anime");
        sqlx::query(
            "INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season) VALUES (1, 1, NULL, NULL, NULL, 1),
             (2, 1, 'A', '进击的巨人', '2013-04-06', 2)",
        )
        .execute(&db)
        .await
        .expect("series");
        let lib = tmp.path().join("lib");
        let s2 = lib.join("进击的巨人 第二季 (2017)/Season 01/进击的巨人 第二季 - S01E03.mkv");
        let other = lib.join("其他番 第二季 (2022)/Season 01/其他番 第二季 - S01E01.mkv");
        for p in [&s2, &other] {
            std::fs::create_dir_all(p.parent().expect("dir")).expect("mkdir");
            std::fs::write(p, b"v").expect("w");
        }
        std::fs::write(s2.with_file_name("进击的巨人 第二季 - S01E03.zh-Hans.ass"), b"s").expect("w");
        let l = Library { db: &db };
        l.register(Some(2), "进击的巨人 第二季", Some(3), &s2, 1, "download", None).await.expect("reg");
        l.register(Some(3), "其他番 第二季", Some(1), &other, 1, "download", None).await.expect("reg");

        assert_eq!(l.migrate_layout(&lib).await.expect("migrate"), 2);
        let show = lib.join("进击的巨人 (2013)");
        assert!(show.join("Season 02/进击的巨人 - S02E03.mkv").exists());
        assert!(show.join("Season 02/进击的巨人 - S02E03.zh-Hans.ass").exists());
        assert!(!lib.join("进击的巨人 第二季 (2017)").exists(), "旧目录清理掉");
        // 还没解析系列的续作：目录名同样不带季数，季数取番名
        assert!(lib.join("其他番 (2022)/Season 02/其他番 - S02E01.mkv").exists());
        assert_eq!(l.migrate_layout(&lib).await.expect("again"), 0, "可重复执行");
    }

    #[tokio::test]
    async fn films_move_beside_the_tv_folder_and_are_found_again_by_scan() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        let lib = tmp.path().join("lib");
        // 柯南的剧场版放进与 TV 同级的「名侦探柯南 剧场版」；纯剧场版系列「哥斯拉 剧场版」
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn, air_date) VALUES (899, 'コナン', '名侦探柯南', '1996-01-08'),
                (2968, 'M1', '名侦探柯南 计时引爆摩天楼', '1997-04-19'), (2969, 'M2', '名侦探柯南 第14号目标', '1998-04-18'),
                (1, 'G1', '哥斯拉 怪兽行星', '2017-11-17'), (2, 'G2', '哥斯拉 决战之都', '2018-05-18');
             INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season, film_title) VALUES
                (2968, 899, 'コナン', '名侦探柯南', '1996-01-08', 0, '名侦探柯南 计时引爆摩天楼 (1997)'),
                (2969, 899, 'コナン', '名侦探柯南', '1996-01-08', 0, '名侦探柯南 第14号目标 (1998)'),
                (1, 1, 'GODZILLA', '哥斯拉', '2017-11-17', 0, '哥斯拉 怪兽行星 (2017)'),
                (2, 1, 'GODZILLA', '哥斯拉', '2017-11-17', 0, '哥斯拉 决战之都 (2018)');",
        )
        .execute(&db)
        .await
        .expect("seed");
        let specials = lib.join("名侦探柯南 (1996)/Specials");
        std::fs::create_dir_all(&specials).expect("mkdir");
        // 旧规则放在 Specials 里、按入库先后编的号
        let (m1, m2) = (specials.join("名侦探柯南 - S00E21.mp4"), specials.join("名侦探柯南 - S00E16.mkv"));
        std::fs::write(&m1, b"m1").expect("w");
        std::fs::write(&m2, b"m2").expect("w");
        std::fs::write(specials.join("名侦探柯南 - S00E21.zh-Hans.ass"), b"s").expect("w");
        let l = Library { db: &db };
        l.register(Some(2968), "名侦探柯南", Some(1), &m1, 2, "scan", None).await.expect("reg");
        l.register(Some(2969), "名侦探柯南", Some(1), &m2, 2, "scan", None).await.expect("reg");
        assert_eq!(l.migrate_layout(&lib).await.expect("migrate"), 2);
        let films = lib.join("名侦探柯南 剧场版");
        assert!(films.join("名侦探柯南 计时引爆摩天楼 (1997)/名侦探柯南 计时引爆摩天楼 (1997).mp4").exists());
        assert!(
            films
                .join("名侦探柯南 计时引爆摩天楼 (1997)/名侦探柯南 计时引爆摩天楼 (1997).zh-Hans.ass")
                .exists()
        );
        assert!(films.join("名侦探柯南 第14号目标 (1998)/名侦探柯南 第14号目标 (1998).mkv").exists());
        assert!(!specials.exists(), "空的 Specials 清理掉");
        assert_eq!(l.migrate_layout(&lib).await.expect("again"), 0, "可重复执行");

        // 用户自己按剧场版结构摆的、不是记下的那一部：不动
        sqlx::raw_sql("INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season) VALUES (899, 899, 'コナン', '名侦探柯南', '1996-01-08', 1)")
            .execute(&db)
            .await
            .expect("seed tv");
        let own = films.join("绀青之拳 (2019)/绀青之拳 (2019).mkv");
        std::fs::create_dir_all(own.parent().expect("dir")).expect("mkdir");
        std::fs::write(&own, b"own").expect("w");
        l.register(Some(899), "名侦探柯南", Some(1), &own, 3, "scan", None).await.expect("reg");
        assert_eq!(l.migrate_layout(&lib).await.expect("own"), 0);
        assert!(own.exists());

        // 重新扫描（登记丢失后）：按剧场版目录名认回各自那一部
        sqlx::query("DELETE FROM media_file").execute(&db).await.expect("clear");
        let godzilla = lib.join("哥斯拉 剧场版/哥斯拉 决战之都 (2018)/哥斯拉 决战之都 (2018).mkv");
        std::fs::create_dir_all(godzilla.parent().expect("dir")).expect("mkdir");
        std::fs::write(&godzilla, b"g2").expect("w");
        l.scan(&lib, "scan").await.expect("scan");
        let rows: Vec<(Option<i64>, Option<i64>, String)> = sqlx::query_as("SELECT anime_id, episode, path FROM media_file ORDER BY anime_id")
            .fetch_all(&db)
            .await
            .expect("rows");
        let ids: Vec<(Option<i64>, Option<i64>)> = rows.iter().map(|(a, e, _)| (*a, *e)).collect();
        let ids: Vec<_> = ids.into_iter().filter(|(a, _)| a.is_some_and(|a| a != 899)).collect();
        assert_eq!(ids, [(Some(2), Some(1)), (Some(2968), Some(1)), (Some(2969), Some(1))], "{rows:?}");
    }

    #[tokio::test]
    async fn unmatched_films_keep_separate_groups_and_restore_history_after_matching() {
        let tmp = tempfile::tempdir().unwrap();
        let db = database::connect(&tmp.path().join("t.db")).await.unwrap();
        let library = Library { db: &db };
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn, air_date, eps) VALUES
                (1, 'Shared Title', '', '2024-01-01', 12), (2, 'Shared Title', '', '2024-01-01', 1);
             INSERT INTO pending_playback (anime_id, episode, position, duration, finished, updated_at)
                VALUES (2, 1, 74, 150, 0, '2026-11-01 00:00:00');",
        )
        .execute(&db)
        .await
        .unwrap();
        let film_title = "Shared Title (2024)";
        for series in ["First", "Second"] {
            let file = tmp.path().join(format!("{series} 剧场版/{film_title}/{film_title}.mp4"));
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, b"video").unwrap();
        }
        let first = format!("First 剧场版 / {film_title}");
        let second = format!("Second 剧场版 / {film_title}");
        assert_eq!(library.scan(tmp.path(), "scan").await.unwrap().added, 2);
        assert_eq!(library.unmatched_under(tmp.path()).await.unwrap().len(), 2);
        assert!(library.assign_title(tmp.path(), &first, 1).await.unwrap().is_empty());
        // 兼容已经登记成无集号的旧文件。
        sqlx::query("UPDATE media_file SET episode = NULL WHERE title = ?")
            .bind(&first)
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(library.match_title(&first, 2).await.unwrap(), 1);
        let matched = library.files_of(Some(2), "").await.unwrap();
        assert_eq!((matched[0].episode, matched[0].position), (Some(1), Some(74.0)));
        assert_eq!(library.files_of(None, &second).await.unwrap()[0].episode, Some(1));

        let new = Path::new(&matched[0].path).with_extension("mkv");
        std::fs::write(&new, b"another version").unwrap();
        assert_eq!(library.scan(tmp.path(), "scan").await.unwrap().added, 1);
        assert_eq!(library.match_title(&first, 2).await.unwrap(), 1);
        let versions = library.files_of(Some(2), "").await.unwrap();
        assert_eq!(versions.iter().map(|file| file.position).collect::<Vec<_>>(), [Some(74.0), Some(74.0)]);

        std::fs::remove_file(&new).unwrap();
        library.check_integrity().await.unwrap();
        let mut tx = db.begin().await.unwrap();
        sqlx::query(
            "INSERT INTO pending_playback (anime_id, episode, position, duration, finished, updated_at) VALUES (2, 1, 89, 150, 0, '2026-11-02 00:00:00')",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
        assert_eq!(Library::restore_pending(&mut tx, None).await.unwrap(), 2);
        tx.commit().await.unwrap();
        std::fs::write(&new, b"another version").unwrap();
        library.scan(tmp.path(), "scan").await.unwrap();
        let versions = library.files_of(Some(2), "").await.unwrap();
        assert!(versions.iter().all(|file| !file.missing && file.position == Some(89.0)));
    }

    #[tokio::test]
    async fn manual_matching_uses_current_season_and_leaves_other_archived_history() {
        let tmp = tempfile::tempdir().unwrap();
        let db = database::connect(&tmp.path().join("t.db")).await.unwrap();
        let library = Library { db: &db };
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn) VALUES (1, 'Matched', '');
             INSERT INTO media_file (id, title, episode, path, size, source, missing, deleted) VALUES
               (1, 'Show', 1, '/Show/Season 01/Show - S01E01.mkv', 4, 'scan', 0, 0),
               (2, 'Show', 2, '/Show/Season 01/Show - S01E02.mkv', 4, 'scan', 1, 1),
               (3, 'Show', 1, '/Show/Season 02/Show - S02E01.mkv', 4, 'scan', 1, 1);
             INSERT INTO playback_history (media_file_id, finished) VALUES (2, 1), (3, 1);",
        )
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(library.match_title("Show", 1).await.unwrap(), 1);
        assert_eq!(library.file(1).await.unwrap().anime_id, Some(1));
        assert_eq!(library.file(2).await.unwrap().anime_id, Some(1));
        let old = library.file(3).await.unwrap();
        assert_eq!((old.anime_id, old.finished), (None, Some(true)));
    }

    #[tokio::test]
    async fn pending_trash_survives_an_offline_source_and_unsubscribe() {
        let tmp = tempfile::tempdir().unwrap();
        let db = database::connect(&tmp.path().join("t.db")).await.unwrap();
        let library = Library { db: &db };
        let original = tmp.path().join("off-line").join("original.mkv");
        sqlx::query("INSERT INTO anime (id, name, name_cn) VALUES (1, 'Test', '')")
            .execute(&db)
            .await
            .unwrap();
        library.register(Some(1), "Test", Some(1), &original, 3, "scan", None).await.unwrap();
        let id = library.files_of(Some(1), "").await.unwrap()[0].id;
        sqlx::query("UPDATE media_file SET trash_pending = 1 WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(library.check_integrity().await.unwrap(), 0);
        assert!(library.entries().await.unwrap()[0].trash_pending);
        let destination = tmp.path().join("planned.mkv");
        std::fs::write(&destination, b"unrelated file").unwrap();
        sqlx::query("INSERT INTO media_move (media_file_id, old_path, new_path) VALUES (?, ?, ?)")
            .bind(id)
            .bind(original.to_string_lossy().as_ref())
            .bind(destination.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(library.migrate_layout(tmp.path()).await.unwrap(), 0);
        assert_eq!(library.file(id).await.unwrap().path, original.to_string_lossy());
        assert_eq!(library.delete_anime(1, tmp.path()).await.unwrap(), 0);
        assert!(library.delete_file(id, tmp.path(), true).await.is_err());
        assert!(library.file(id).await.unwrap().trash_pending);

        std::fs::create_dir_all(original.parent().unwrap()).unwrap();
        std::fs::write(&original, b"replacement").unwrap();
        library.check_integrity().await.unwrap();
        assert!(!library.file(id).await.unwrap().trash_pending);
        assert!(library.delete_file(id, tmp.path(), true).await.is_err());
        assert_eq!(std::fs::read(&original).unwrap(), b"replacement");
        library.delete_file(id, tmp.path(), false).await.unwrap();
        let moves: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM media_move").fetch_one(&db).await.unwrap();
        assert_eq!(moves, 0);
        assert_eq!(std::fs::read(&destination).unwrap(), b"unrelated file");
    }

    #[tokio::test]
    async fn imported_standard_files_join_series_folder() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn, air_date) VALUES (1, 'A', '租借女友', '2020-07-11'), (5, 'A5', '租借女友 第五季', '2026-01-01'),
                    (6, 'B', '没解析的番 第二季', '2026-01-01');
             INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season) VALUES (5, 1, 'A', '租借女友', '2020-07-11', 5);",
        )
        .execute(&db)
        .await
        .expect("seed");
        let lib = tmp.path().join("lib");
        let standard = lib.join("租借女友 第五季 (2026)/Season 01/租借女友 第五季 - S01E02.mkv");
        let loose = lib.join("租借女友 第五季 (2026)/[G] Kanojo 03.mkv");
        let unresolved = lib.join("没解析的番 第二季 (2026)/Season 01/没解析的番 第二季 - S01E01.mkv");
        for p in [&standard, &loose, &unresolved] {
            std::fs::create_dir_all(p.parent().expect("dir")).expect("mkdir");
            std::fs::write(p, b"v").expect("w");
        }
        let l = Library { db: &db };
        l.register(Some(5), "租借女友 第五季", Some(2), &standard, 1, "scan", None).await.expect("reg");
        l.register(Some(5), "租借女友 第五季", Some(3), &loose, 1, "scan", None).await.expect("reg");
        l.register(Some(6), "没解析的番 第二季", Some(1), &unresolved, 1, "import", None)
            .await
            .expect("reg");

        assert_eq!(l.migrate_layout(&lib).await.expect("migrate"), 1);
        assert!(
            lib.join("租借女友 (2020)/Season 05/租借女友 - S05E02.mkv").exists(),
            "标准命名的扫描文件并入系列目录"
        );
        assert!(loose.exists(), "非标准命名的扫描文件不动");
        assert!(unresolved.exists(), "未解析系列的扫描文件不动");

        // 衍生作品（季数 0）整部挪进系列 Specials；续作目录里已规整的特别篇也并入系列 Specials，编号各取空号
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn, air_date) VALUES (7, 'M', '剧场版 租借女友', '2024-01-01');
             INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season) VALUES (7, 1, 'A', '租借女友', '2020-07-11', 0);",
        )
        .execute(&db)
        .await
        .expect("seed");
        let film = lib.join("剧场版 租借女友 (2024)/Season 01/剧场版 租借女友 - S01E01.mp4");
        let special = lib.join("租借女友 第五季 (2026)/Specials/租借女友 第五季 - S00E01.mkv");
        for (p, body) in [(&film, b"film".as_slice()), (&special, b"sp".as_slice())] {
            std::fs::create_dir_all(p.parent().expect("dir")).expect("mkdir");
            std::fs::write(p, body).expect("w");
        }
        l.register(Some(7), "剧场版 租借女友", Some(1), &film, 4, "scan", None).await.expect("reg");
        l.register(Some(5), "租借女友 第五季", None, &special, 2, "scan", None).await.expect("reg");
        assert_eq!(l.migrate_layout(&lib).await.expect("migrate"), 2);
        let specials = lib.join("租借女友 (2020)/Specials");
        let mut names: Vec<_> = std::fs::read_dir(&specials)
            .expect("dir")
            .map(|e| e.expect("e").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["租借女友 - S00E01.mp4", "租借女友 - S00E02.mkv"]);
        assert!(!lib.join("剧场版 租借女友 (2024)").exists() && !lib.join("租借女友 第五季 (2026)/Specials").exists());
        assert_eq!(l.migrate_layout(&lib).await.expect("again"), 0, "特别篇不会反复改号");

        // 系列目录里续作的文件在续作未入库时被扫描记到第一季名下：季号对不上，不改成第一季
        sqlx::query("INSERT INTO anime_series (anime_id, root_id, season) VALUES (1, 1, 1)")
            .execute(&db)
            .await
            .expect("s1");
        let s2 = lib.join("租借女友 (2020)/Season 02/租借女友 - S02E03.mkv");
        std::fs::create_dir_all(s2.parent().expect("dir")).expect("mkdir");
        std::fs::write(&s2, b"v").expect("w");
        l.register(Some(1), "租借女友", Some(3), &s2, 1, "scan", None).await.expect("reg");
        assert_eq!(l.migrate_layout(&lib).await.expect("migrate"), 0);
        assert!(s2.exists() && !lib.join("租借女友 (2020)/Season 01/租借女友 - S01E03.mkv").exists());

        // 用户自建、目录名与系列目录不同的 `Season 02`（续作未入库、被记到第一季名下）：也不动
        let custom = lib.join("租借女友/Season 02/租借女友 - S02E07.mkv");
        std::fs::create_dir_all(custom.parent().expect("dir")).expect("mkdir");
        std::fs::write(&custom, b"v").expect("w");
        l.register(Some(1), "租借女友", Some(7), &custom, 1, "scan", None).await.expect("reg");
        assert_eq!(l.migrate_layout(&lib).await.expect("migrate"), 0);
        assert!(custom.exists());

        // 旧规则挪进过本系列某部番自己的目录（原季号 2）、新规则归到系列第 6 季：照常挪过去
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn, air_date) VALUES (8, 'A6', '租借女友 外传', '2027-01-01');
             INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season) VALUES (8, 1, 'A', '租借女友', '2020-07-11', 6);",
        )
        .execute(&db)
        .await
        .expect("seed");
        let moved_before = lib.join("租借女友 外传 (2027)/Season 02/租借女友 外传 - S02E01.mkv");
        std::fs::create_dir_all(moved_before.parent().expect("dir")).expect("mkdir");
        std::fs::write(&moved_before, b"v").expect("w");
        l.register(Some(8), "租借女友 外传", Some(1), &moved_before, 1, "scan", None)
            .await
            .expect("reg");
        assert_eq!(l.migrate_layout(&lib).await.expect("migrate"), 1);
        assert!(lib.join("租借女友 (2020)/Season 06/租借女友 - S06E01.mkv").exists());
    }

    #[tokio::test]
    async fn confirmed_imports_follow_rule_changes() {
        let tmp = tempfile::tempdir().expect("tmp");
        let db = database::connect(&tmp.path().join("t.db")).await.expect("db");
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn, air_date) VALUES (1, 'DB', '龙珠', '1986-02-26'), (2, 'DBZ', '龙珠Z', '1989-04-26');
             INSERT INTO anime_series (anime_id, root_id, root_name, root_name_cn, root_air_date, season) VALUES (1, 1, NULL, NULL, NULL, 1),
                    (2, 1, 'DB', '龙珠', '1986-02-26', 2);",
        )
        .execute(&db)
        .await
        .expect("seed");
        let lib = tmp.path().join("lib");
        let z = lib.join("龙珠 (1986)/Season 02/龙珠 - S02E05.mkv");
        std::fs::create_dir_all(z.parent().expect("dir")).expect("mkdir");
        std::fs::write(&z, b"v").expect("w");
        let l = Library { db: &db };
        l.register(Some(2), "龙珠Z", Some(5), &z, 1, "scan", None).await.expect("reg");
        // 旧规则下已在应在的位置：确认归属，不挪
        assert_eq!(l.migrate_layout(&lib).await.expect("migrate"), 0);
        // 新规则把龙珠Z拆成独立作品：已确认归属的文件照常挪出系列目录
        sqlx::query("UPDATE anime_series SET root_id = 2, root_name = NULL, root_name_cn = NULL, root_air_date = NULL, season = 1 WHERE anime_id = 2")
            .execute(&db)
            .await
            .expect("u");
        assert_eq!(l.migrate_layout(&lib).await.expect("migrate"), 1);
        assert!(lib.join("龙珠Z (1989)/Season 01/龙珠Z - S01E05.mkv").exists());
        assert!(!z.exists());
    }

    #[tokio::test]
    async fn layout_finishes_shifting_more_than_five_files() {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("shift.sqlite")).await.unwrap();
        let lib = tmp.path().join("media");
        std::fs::create_dir_all(&lib).unwrap();
        sqlx::query("INSERT INTO anime(id,name) VALUES (1,'Audit Shift')").execute(&db).await.unwrap();
        let library = Library { db: &db };
        let folder = super::super::series::Folder::from_row("Audit Shift".into(), None, None, 0);
        for ep in 1..=8 {
            let path = folder.episode(&lib, ep, "mkv");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, ep.to_string()).unwrap();
            library
                .register(Some(1), "Audit Shift", Some(i64::from(ep + 1)), &path, 1, "download", None)
                .await
                .unwrap();
        }
        let first = library.migrate_layout(&lib).await.unwrap();
        let after = library
            .files_of(Some(1), "")
            .await
            .unwrap()
            .into_iter()
            .filter(|row| row.path != folder.episode(&lib, row.episode.unwrap() as u32, "mkv").to_string_lossy())
            .count();
        let second = library.migrate_layout(&lib).await.unwrap();
        assert_eq!((first, after, second), (8, 0, 0));
    }
}
