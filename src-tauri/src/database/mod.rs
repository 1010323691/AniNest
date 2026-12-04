//! SQLite 连接池与迁移。启用 WAL、外键约束与忙等待，保证并发访问时的一致性。

use std::path::Path;
use std::time::Duration;

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

use crate::core::AppResult;
use crate::providers::bangumi::decode_html_entities;

pub async fn connect(file: &Path) -> AppResult<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .filename(file)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    migrate_bangumi_titles(&pool).await?;
    Ok(pool)
}

async fn migrate_bangumi_titles(pool: &SqlitePool) -> AppResult<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // 标记和修正一起提交，避免重启时再次解码标题里原本就要显示的实体文本。
    let marked = sqlx::query("INSERT INTO app_settings (key, value) VALUES ('migration.bangumi_title_entities', '1') ON CONFLICT(key) DO NOTHING")
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if marked != 0 {
        let rows: Vec<(i64, String, String)> = sqlx::query_as("SELECT id, name, name_cn FROM anime WHERE instr(name, '&') > 0 OR instr(name_cn, '&') > 0")
            .fetch_all(&mut *tx)
            .await?;
        for (id, name, name_cn) in rows {
            let decoded_name = decode_html_entities(&name);
            let decoded_cn = decode_html_entities(&name_cn);
            if decoded_name == name && decoded_cn == name_cn {
                continue;
            }

            sqlx::query("UPDATE anime SET name = ?, name_cn = ? WHERE id = ?")
                .bind(decoded_name.as_ref())
                .bind(decoded_cn.as_ref())
                .bind(id)
                .execute(&mut *tx)
                .await?;

            // 订阅初建时用显示名作为关键词，只同步仍与旧显示名相同的值。
            let old_keyword = if name_cn.trim().is_empty() { &name } else { &name_cn };
            let new_keyword = if decoded_cn.trim().is_empty() {
                decoded_name.as_ref()
            } else {
                decoded_cn.as_ref()
            };
            if new_keyword != old_keyword {
                sqlx::query("UPDATE subscription SET keyword = ? WHERE anime_id = ? AND keyword = ?")
                    .bind(new_keyword)
                    .bind(id)
                    .bind(old_keyword)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 两个分支各加一个同号迁移时，合并后都能编译，但已执行过其中一个的数据库会启动失败：迁移编号必须唯一
    #[test]
    fn migration_versions_are_unique() {
        let migrator = sqlx::migrate!("./migrations");
        let mut versions: Vec<i64> = migrator.iter().map(|m| m.version).collect();
        let total = versions.len();
        versions.sort_unstable();
        versions.dedup();
        assert_eq!(versions.len(), total, "迁移编号重复");
    }
    use crate::config::{Settings, Theme, load_settings, save_settings};

    #[tokio::test]
    async fn migrates_legacy_bangumi_titles_and_default_keywords_once() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("legacy.db");
        let old_pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&path).create_if_missing(true))
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&old_pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO anime (id, name, name_cn) VALUES (1, 'A &amp; B', '甲 &amp;amp; 乙'), (2, 'C &#38; D', '丙 &amp; 丁');
             INSERT INTO subscription (anime_id, keyword) VALUES (1, '甲 &amp;amp; 乙'), (2, '自定义 &amp; 关键词');",
        )
        .execute(&old_pool)
        .await
        .unwrap();
        old_pool.close().await;

        for _ in 0..2 {
            let pool = connect(&path).await.unwrap();
            let rows: Vec<(String, String, String)> =
                sqlx::query_as("SELECT a.name, a.name_cn, s.keyword FROM anime a JOIN subscription s ON s.anime_id = a.id ORDER BY a.id")
                    .fetch_all(&pool)
                    .await
                    .unwrap();
            let titles: Vec<_> = rows
                .iter()
                .map(|(name, name_cn, keyword)| (name.as_str(), name_cn.as_str(), keyword.as_str()))
                .collect();
            assert_eq!(titles, [("A & B", "甲 &amp; 乙", "甲 &amp; 乙"), ("C & D", "丙 & 丁", "自定义 &amp; 关键词")]);
            pool.close().await;
        }
    }

    #[tokio::test]
    async fn migrates_and_roundtrips_settings() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let pool = connect(&tmp.path().join("番栖.db")).await.expect("connect");

        assert_eq!(load_settings(&pool).await.expect("load"), Settings::default());

        let mut s = Settings::default();
        s.general.theme = Theme::Light;
        save_settings(&pool, &s).await.expect("save");
        save_settings(&pool, &s).await.expect("save is idempotent");
        assert_eq!(load_settings(&pool).await.expect("load").general.theme, Theme::Light);
        pool.close().await;

        // 迁移可重复执行
        let pool = connect(&tmp.path().join("番栖.db")).await.expect("reconnect");
        assert_eq!(load_settings(&pool).await.expect("load").general.theme, Theme::Light);
    }

    #[tokio::test]
    async fn corrupt_settings_fall_back_to_defaults() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let pool = connect(&tmp.path().join("a.db")).await.expect("connect");
        sqlx::query("INSERT INTO app_settings (key, value) VALUES ('settings', '{not json')")
            .execute(&pool)
            .await
            .expect("insert");
        assert_eq!(load_settings(&pool).await.expect("load"), Settings::default());
        let (raw,): (String,) = sqlx::query_as("SELECT value FROM app_settings WHERE key = 'settings.corrupt'")
            .fetch_one(&pool)
            .await
            .expect("backup kept");
        assert_eq!(raw, "{not json");
    }
}
