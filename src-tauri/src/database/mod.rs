//! SQLite 连接池与迁移。启用 WAL、外键约束与忙等待，保证并发访问时的一致性。

use std::path::Path;
use std::time::Duration;

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

use crate::core::AppResult;
use crate::providers::bangumi::decode_html_entities;

/// 迁移前快照保留的份数
pub const KEEP_BACKUPS: usize = 5;

/// 打开数据库；有待执行的迁移时先把现有数据库快照到 `backups`（`VACUUM INTO`，一致且不含 WAL），迁移失败也能回退
pub async fn connect_with_backup(file: &Path, backups: &Path) -> AppResult<SqlitePool> {
    if let Err(e) = snapshot_before_migrate(file, backups).await {
        // 快照失败不阻止启动：迁移本身在事务里执行
        tracing::warn!(error = %e, "迁移前备份数据库失败");
    }
    connect(file).await
}

/// 返回生成的快照路径；没有待执行迁移或数据库还不存在时为 None
pub async fn snapshot_before_migrate(file: &Path, backups: &Path) -> AppResult<Option<std::path::PathBuf>> {
    if !file.is_file() {
        return Ok(None);
    }
    let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(file).busy_timeout(Duration::from_secs(5))).await?;
    let result = async {
        let has_table: Option<(String,)> = sqlx::query_as("SELECT name FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'")
            .fetch_optional(&pool)
            .await?;
        if has_table.is_none() {
            return Ok(None);
        }
        let applied: Vec<(i64,)> = sqlx::query_as("SELECT version FROM _sqlx_migrations WHERE success = 1")
            .fetch_all(&pool)
            .await?;
        let applied: std::collections::HashSet<i64> = applied.into_iter().map(|(v,)| v).collect();
        let pending = sqlx::migrate!("./migrations").iter().any(|m| !applied.contains(&m.version));
        if !pending {
            return Ok(None);
        }
        std::fs::create_dir_all(backups)?;
        let latest = applied.iter().max().copied().unwrap_or(0);
        let name = format!("aninest-pre-migrate-v{latest:04}-{}.db", chrono::Local::now().format("%Y%m%d-%H%M%S"));
        let target = backups.join(name);
        sqlx::query("VACUUM INTO ?").bind(target.to_string_lossy().as_ref()).execute(&pool).await?;
        tracing::info!(path = %target.display(), "迁移前已备份数据库");
        prune_backups(backups, "aninest-pre-migrate-", KEEP_BACKUPS);
        AppResult::Ok(Some(target))
    }
    .await;
    pool.close().await;
    result
}

/// 只保留最新的 `keep` 份同前缀快照（文件名里带时间，按名字排序即按时间）
pub fn prune_backups(dir: &Path, prefix: &str, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut names: Vec<_> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(prefix) && n.ends_with(".db"))
        .collect();
    // 按时间戳排序（版本号部分可能不同，取最后 15 个字符的时间）
    names.sort_by(|a, b| a[a.len().saturating_sub(18)..].cmp(&b[b.len().saturating_sub(18)..]));
    let excess = names.len().saturating_sub(keep);
    for name in names.into_iter().take(excess) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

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

    run_migrations(&pool).await?;
    migrate_bangumi_titles(&pool).await?;
    Ok(pool)
}

async fn run_migrations(pool: &SqlitePool) -> AppResult<()> {
    use sha2::{Digest, Sha384};
    use sqlx::migrate::{MigrateError, Migrator};

    let migrator = sqlx::migrate!("./migrations");
    match migrator.run(pool).await {
        Err(MigrateError::VersionMismatch(1..=39)) => {}
        result => return Ok(result?),
    }

    // Windows 1.0.2/1.0.3 将 1–39 号 SQL 以 CRLF 打包。只在内存中匹配已执行的
    // 同版脚本，保留原库校验值以便回退。未执行的迁移一律使用 LF。
    let applied: std::collections::HashMap<i64, Vec<u8>> =
        sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations WHERE success = 1 AND version BETWEEN 1 AND 39")
            .fetch_all(pool)
            .await?
            .into_iter()
            .collect();
    let mut migrations: Vec<_> = migrator.iter().cloned().collect();
    for migration in &mut migrations {
        let Some(saved) = applied.get(&migration.version) else { continue };
        if saved.as_slice() == migration.checksum.as_ref() {
            continue;
        }
        let legacy = Sha384::digest(migration.sql.as_str().replace('\n', "\r\n"));
        if saved.as_slice() != legacy.as_slice() {
            return Err(MigrateError::VersionMismatch(migration.version).into());
        }
        migration.checksum = legacy.to_vec().into();
    }
    Migrator::with_migrations(migrations).run(pool).await?;
    Ok(())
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

    #[test]
    fn released_migrations_are_immutable() {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        for m in sqlx::migrate!("./migrations").iter().filter(|m| m.version <= 39) {
            digest.update(&m.checksum);
        }
        assert_eq!(
            digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
            "fec7de26daaefa44914348c2fdc3247ffb0bf5d6a267e8bc2e2cc06a36253d64"
        );
    }

    /// 1.1.0 发布的第 40 号迁移（弹幕表）：发布后逐字节冻结
    #[test]
    fn released_migrations_1_1_0_are_immutable() {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        for m in sqlx::migrate!("./migrations").iter().filter(|m| m.version == 40) {
            digest.update(&m.checksum);
        }
        assert_eq!(
            digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
            "cae2268d7ba15f410cc7e1fa35b9238b56f4181f462e1d7529dd4d3e8b51a68c"
        );
    }

    /// 1.2.0 发布的第 41 号迁移（账号同步）：发布后逐字节冻结
    #[test]
    fn released_migrations_1_2_0_are_immutable() {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        for m in sqlx::migrate!("./migrations").iter().filter(|m| m.version == 41) {
            digest.update(&m.checksum);
        }
        assert_eq!(
            digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
            "e2357b5048813b484c294a4a65e9af26259d08ecee577053ed02436594003adb"
        );
    }

    #[tokio::test]
    async fn windows_crlf_upgrade_preserves_data_and_rejects_unknown_checksums() {
        use sqlx::SqlSafeStr;
        use sqlx::migrate::{MigrateError, Migration, Migrator};

        for last in [38, 39] {
            let tmp = tempfile::tempdir().unwrap();
            let db = tmp.path().join("aninest.db");
            let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db).create_if_missing(true))
                .await
                .unwrap();
            let current = sqlx::migrate!("./migrations");
            let old = Migrator::with_migrations(
                current
                    .iter()
                    .filter(|m| m.version <= last)
                    .map(|m| {
                        let sql = sqlx::AssertSqlSafe(m.sql.as_str().replace('\n', "\r\n")).into_sql_str();
                        Migration::new(m.version, m.description.clone(), m.migration_type, sql, m.no_tx)
                    })
                    .collect(),
            );
            old.run(&pool).await.unwrap();
            sqlx::query("INSERT INTO anime (id, name) VALUES (7, '保留')").execute(&pool).await.unwrap();
            assert!(matches!(current.run(&pool).await, Err(MigrateError::VersionMismatch(1))));
            pool.close().await;

            for _ in 0..2 {
                let pool = connect_with_backup(&db, &tmp.path().join("backups")).await.unwrap();
                let name: String = sqlx::query_scalar("SELECT name FROM anime WHERE id = 7").fetch_one(&pool).await.unwrap();
                assert_eq!(name, "保留");
                let checks: Vec<Vec<u8>> = sqlx::query_scalar("SELECT checksum FROM _sqlx_migrations ORDER BY version")
                    .fetch_all(&pool)
                    .await
                    .unwrap();
                let expected: Vec<_> = old
                    .iter()
                    .chain(current.iter().filter(|m| m.version > last))
                    .map(|m| m.checksum.to_vec())
                    .collect();
                assert_eq!(checks, expected);
                pool.close().await;
            }
            let pool = connect(&db).await.unwrap();
            sqlx::query("UPDATE _sqlx_migrations SET checksum = zeroblob(48) WHERE version = 2")
                .execute(&pool)
                .await
                .unwrap();
            assert!(matches!(
                run_migrations(&pool).await,
                Err(crate::core::AppError::Migrate(MigrateError::VersionMismatch(2)))
            ));
            pool.close().await;
        }
    }

    /// 1.1.x 升级到账号同步：追番、进度保留，原有追番不受「待确认下载」影响，重复启动不再改动
    #[tokio::test]
    async fn account_sync_upgrade_preserves_follows_and_progress() {
        use sqlx::migrate::Migrator;
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("aninest.db");
        let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db).create_if_missing(true))
            .await
            .unwrap();
        let old = Migrator::with_migrations(sqlx::migrate!("./migrations").iter().filter(|m| m.version <= 40).cloned().collect());
        old.run(&pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO anime (id, name) VALUES (7, '保留'); INSERT INTO subscription (anime_id, keyword, start_episode) VALUES (7, '词', 3);
             INSERT INTO episode_progress (anime_id, episode_key, position, updated_at) VALUES (7, 'ep:3', 60, '2026-01-01T00:00:00Z');",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
        for _ in 0..2 {
            let pool = connect_with_backup(&db, &tmp.path().join("backups")).await.unwrap();
            let row: (String, i64, bool, String) =
                sqlx::query_as("SELECT keyword, start_episode, download_hold, local_skipped FROM subscription WHERE anime_id = 7")
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(row, ("词".into(), 3, false, String::new()));
            let position: f64 = sqlx::query_scalar("SELECT position FROM episode_progress WHERE anime_id = 7")
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(position, 60.0);
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM cloud_sync_item")
                    .fetch_one(&pool)
                    .await
                    .unwrap(),
                0
            );
            pool.close().await;
        }
    }

    #[tokio::test]
    async fn snapshots_only_when_migrations_are_pending() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("aninest.db");
        let backups = tmp.path().join("backups");
        // 全新安装：没有数据库，不快照
        assert!(snapshot_before_migrate(&db, &backups).await.unwrap().is_none());
        let pool = connect_with_backup(&db, &backups).await.unwrap();
        sqlx::query("INSERT INTO anime (id, name) VALUES (7, 'x')").execute(&pool).await.unwrap();
        // 已是最新：不快照
        pool.close().await;
        assert!(snapshot_before_migrate(&db, &backups).await.unwrap().is_none());
        // 模拟旧版本：暂时移走最后一个迁移的记录
        let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db)).await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE m AS SELECT * FROM _sqlx_migrations WHERE version = (SELECT MAX(version) FROM _sqlx_migrations);
             DELETE FROM _sqlx_migrations WHERE version IN (SELECT version FROM m);",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
        let snap = snapshot_before_migrate(&db, &backups).await.unwrap().expect("snapshot");
        let copy = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&snap)).await.unwrap();
        let (name,): (String,) = sqlx::query_as("SELECT name FROM anime WHERE id = 7").fetch_one(&copy).await.unwrap();
        assert_eq!(name, "x");
        copy.close().await;
        assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 1);
    }

    #[test]
    fn keeps_latest_backups() {
        let tmp = tempfile::tempdir().unwrap();
        for ts in ["20260101-000000", "20260102-000000", "20260103-000000"] {
            std::fs::write(tmp.path().join(format!("aninest-pre-migrate-v0021-{ts}.db")), b"").unwrap();
        }
        std::fs::write(tmp.path().join("aninest-pre-migrate-v0001-20250101-000000.db"), b"").unwrap();
        prune_backups(tmp.path(), "aninest-pre-migrate-", 2);
        let mut left: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["aninest-pre-migrate-v0021-20260102-000000.db", "aninest-pre-migrate-v0021-20260103-000000.db"]
        );
    }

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
