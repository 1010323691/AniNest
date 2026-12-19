//! 弹幕的两张表：远端缓存（`danmaku_cache`，可随时清掉重拉）与用户自己发的弹幕（`danmaku_local`，永不清理）。

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex as StdMutex};

use sqlx::SqlitePool;

use super::Comment;
use crate::core::AppResult;

/// 多久没看过的缓存在启动时清掉
const KEEP_UNVIEWED_SECS: i64 = 7 * 24 * 3600;

/// 同一个缓存键同时只发一次请求：后到的等先到的写完缓存再读
static INFLIGHT: LazyLock<StdMutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = LazyLock::new(Default::default);

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// 带缓存的读取。`fresh(内容, 已缓存秒数)` 为真时直接用缓存；否则请求，成功写入缓存，
/// 失败时有旧缓存就退回旧缓存。每次读取都记下观看时间，供 [`prune`] 判断
pub async fn cached<F, Fut>(db: &SqlitePool, key: &str, fresh: impl Fn(&str, i64) -> bool, fetch: F) -> AppResult<String>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = AppResult<String>>,
{
    let lock = INFLIGHT.lock().unwrap_or_else(|e| e.into_inner()).entry(key.to_owned()).or_default().clone();
    let result = async {
        let _turn = lock.lock().await;
        let row: Option<(String, i64)> = sqlx::query_as("SELECT body, fetched_at FROM danmaku_cache WHERE key = ?")
            .bind(key)
            .fetch_optional(db)
            .await?;
        let at = now();
        if let Some((body, fetched)) = &row
            && fresh(body, at - fetched)
        {
            touch(db, key, at).await?;
            return Ok(body.clone());
        }
        match fetch().await {
            Ok(body) => {
                sqlx::query(
                    "INSERT INTO danmaku_cache (key, body, fetched_at, viewed_at) VALUES (?, ?, ?, ?)
                     ON CONFLICT(key) DO UPDATE SET body = excluded.body, fetched_at = excluded.fetched_at, viewed_at = excluded.viewed_at",
                )
                .bind(key)
                .bind(&body)
                .bind(at)
                .bind(at)
                .execute(db)
                .await?;
                Ok(body)
            }
            Err(e) => match row {
                Some((body, _)) => {
                    tracing::warn!(key, error = %e, "弹幕请求失败，使用旧缓存");
                    touch(db, key, at).await?;
                    Ok(body)
                }
                None => Err(e),
            },
        }
    }
    .await;
    let mut map = INFLIGHT.lock().unwrap_or_else(|e| e.into_inner());
    // 表里一份、自己一份：没有别人在等就清掉这个键
    if map.get(key).is_some_and(|l| Arc::ptr_eq(l, &lock)) && Arc::strong_count(&lock) <= 2 {
        map.remove(key);
    }
    result
}

async fn touch(db: &SqlitePool, key: &str, at: i64) -> AppResult<()> {
    sqlx::query("UPDATE danmaku_cache SET viewed_at = ? WHERE key = ?")
        .bind(at)
        .bind(key)
        .execute(db)
        .await?;
    Ok(())
}

/// 清掉一周没看过的远端缓存；只动缓存表，不碰用户自己发的弹幕
/// 让缓存立即过期（下次重新请求），但保留旧副本供请求失败时回退
pub async fn expire(db: &SqlitePool, key: &str) {
    if let Err(e) = sqlx::query("UPDATE danmaku_cache SET fetched_at = 0 WHERE key = ?").bind(key).execute(db).await {
        tracing::warn!(key, error = %e, "弹幕缓存标记过期失败");
    }
}

pub async fn prune(db: &SqlitePool) {
    if let Err(e) = sqlx::query("DELETE FROM danmaku_cache WHERE viewed_at < ?")
        .bind(now() - KEEP_UNVIEWED_SECS)
        .execute(db)
        .await
    {
        tracing::warn!(error = %e, "清理弹幕缓存失败");
    }
}

pub async fn list_local(db: &SqlitePool, anime_id: i64, episode_key: &str) -> AppResult<Vec<Comment>> {
    let rows: Vec<(f64, i64, i64, String)> =
        sqlx::query_as("SELECT time, mode, color, text FROM danmaku_local WHERE anime_id = ? AND episode_key = ? ORDER BY time, id")
            .bind(anime_id)
            .bind(episode_key)
            .fetch_all(db)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(time, mode, color, text)| Comment {
            time,
            mode: mode as u8,
            color: color as u32,
            text,
            source: super::Source::Local,
        })
        .collect())
}

/// 写入一条本地弹幕；`created_at` 用毫秒，连续发相同内容也不会被唯一索引吞掉
pub async fn add_local(db: &SqlitePool, anime_id: i64, episode_key: &str, c: &Comment) -> AppResult<()> {
    sqlx::query("INSERT OR IGNORE INTO danmaku_local (anime_id, episode_key, time, mode, color, text, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(anime_id)
        .bind(episode_key)
        .bind(c.time)
        .bind(c.mode as i64)
        .bind(c.color as i64)
        .bind(&c.text)
        .bind(chrono::Utc::now().timestamp_millis())
        .execute(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::core::AppError;

    async fn db() -> (tempfile::TempDir, SqlitePool) {
        let tmp = tempfile::tempdir().unwrap();
        let db = crate::database::connect(&tmp.path().join("test.db")).await.unwrap();
        (tmp, db)
    }

    #[tokio::test]
    async fn caches_refreshes_and_falls_back_to_stale_copy() {
        let (_tmp, db) = db().await;
        let calls = AtomicUsize::new(0);
        let fetch = |body: &'static str| {
            calls.fetch_add(1, Ordering::SeqCst);
            async move { Ok(body.to_owned()) }
        };
        assert_eq!(cached(&db, "ep:1", |_, _| true, || fetch("a")).await.unwrap(), "a");
        assert_eq!(cached(&db, "ep:1", |_, _| true, || fetch("b")).await.unwrap(), "a", "新鲜时不请求");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(cached(&db, "ep:1", |_, _| false, || fetch("b")).await.unwrap(), "b", "过期后重新请求");
        let failed = cached(&db, "ep:1", |_, _| false, || async { Err::<String, _>(AppError::Network("x".into())) }).await;
        assert_eq!(failed.unwrap(), "b", "失败时退回旧缓存");
        let missing = cached(&db, "ep:2", |_, _| false, || async { Err::<String, _>(AppError::Network("x".into())) }).await;
        assert!(missing.is_err(), "没有缓存时如实报错");
    }

    #[tokio::test]
    async fn concurrent_reads_of_one_key_fetch_once() {
        let (_tmp, db) = db().await;
        let calls = Arc::new(AtomicUsize::new(0));
        let fresh = |_: &str, age: i64| age < 60;
        let run = || {
            let calls = calls.clone();
            cached(&db, "map:9", fresh, move || async move {
                calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                Ok("x".to_owned())
            })
        };
        let (a, b) = tokio::join!(run(), run());
        assert_eq!((a.unwrap(), b.unwrap()), ("x".into(), "x".into()));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn prune_only_drops_unviewed_cache() {
        let (_tmp, db) = db().await;
        let old = now() - KEEP_UNVIEWED_SECS - 10;
        sqlx::query("INSERT INTO danmaku_cache VALUES ('ep:old', 'x', ?, ?), ('ep:new', 'y', ?, ?)")
            .bind(old)
            .bind(old)
            .bind(old)
            .bind(now())
            .execute(&db)
            .await
            .unwrap();
        let mine = Comment {
            time: 3.0,
            mode: 1,
            color: 0xFFFFFF,
            text: "到此一游".into(),
            source: super::super::Source::Local,
        };
        add_local(&db, 7, "ep:1", &mine).await.unwrap();
        // 很久以前发的本地弹幕也不能被清掉
        sqlx::query("UPDATE danmaku_local SET created_at = 0").execute(&db).await.unwrap();
        prune(&db).await;
        let keys: Vec<(String,)> = sqlx::query_as("SELECT key FROM danmaku_cache").fetch_all(&db).await.unwrap();
        assert_eq!(keys, vec![("ep:new".to_owned(),)]);
        assert_eq!(list_local(&db, 7, "ep:1").await.unwrap(), vec![mine]);
        assert!(list_local(&db, 7, "ep:2").await.unwrap().is_empty());
    }
}
