//! 升级演练：在真实数据的副本上跑一遍新版本启动时的自动迁移，检查媒体库整理有没有丢文件、挪错位置。
//!
//! 由 `scripts/upgrade-rehearsal.sh` 准备数据（NAS 数据库快照 + 按目录树造的假文件）后调用：
//!
//! ```text
//! REHEARSAL_DB=<数据库副本> REHEARSAL_LIBRARY=<假媒体库> cargo test --lib rehearsal -- --ignored --nocapture
//! ```
//!
//! 步骤与新版本启动时一致：数据库迁移 → 重新解析资源 → 按现有记录整理媒体库 → 联网重新解析系列 → 再整理一次；
//! 最后对剧场版等单集番按新规则选一次源（只在副本里），报告会触发哪些下载。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::library::service::Library;
use crate::providers::bangumi::Bangumi;
use crate::providers::http::Http;
use crate::providers::release_parser::PARSER_VERSION;
use crate::subscription::service::SubscriptionService;

fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

#[tokio::test]
#[ignore = "升级演练：由 scripts/upgrade-rehearsal.sh 准备数据后运行"]
async fn rehearse_upgrade() {
    let db_path = PathBuf::from(std::env::var("REHEARSAL_DB").expect("REHEARSAL_DB"));
    let library_dir = PathBuf::from(std::env::var("REHEARSAL_LIBRARY").expect("REHEARSAL_LIBRARY"));
    let db = crate::database::connect(&db_path).await.expect("打开数据库并执行迁移");
    let settings = crate::config::load_settings(&db).await.expect("读取设置");
    let disk_before = files_under(&library_dir);

    // 1. 解析规则变了：重新解析已入库的资源（同启动时 init_state）
    let subs = SubscriptionService { db: &db };
    let stale: Vec<(i64,)> = sqlx::query_as("SELECT DISTINCT subscription_id FROM release WHERE parser_version < ?")
        .bind(PARSER_VERSION)
        .fetch_all(&db)
        .await
        .unwrap();
    for (id,) in &stale {
        subs.reparse(&subs.get(*id).await.unwrap()).await.expect("重新解析资源");
    }
    println!("重新解析资源：{} 个订阅", stale.len());

    let before: BTreeMap<i64, (String, Option<i64>, Option<i64>)> =
        sqlx::query_as::<_, (i64, String, Option<i64>, Option<i64>)>("SELECT id, path, anime_id, episode FROM media_file WHERE missing = 0 AND deleted = 0")
            .fetch_all(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|(id, path, anime, ep)| (id, (path, anime, ep)))
            .collect();

    // 2. 启动时先按现有记录整理一次，再联网解析系列（规则版本变了，全部重算），解析完再整理
    let library = Library { db: &db };
    let first = library.migrate_layout(&library_dir).await.expect("整理媒体库");
    let bangumi = Bangumi::new(Arc::new(Http::new(&settings.network, db.clone()).expect("http")));
    let mut resolved = 0;
    loop {
        let n = crate::library::series::resolve_pending(&db, &bangumi).await.expect("解析系列");
        resolved += n;
        let left: (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM anime a WHERE NOT EXISTS (SELECT 1 FROM anime_series sr WHERE sr.anime_id = a.id AND sr.version >= ?)
               AND (EXISTS (SELECT 1 FROM media_file m WHERE m.anime_id = a.id AND m.missing = 0) OR EXISTS (SELECT 1 FROM subscription s WHERE s.anime_id = a.id))",
        )
        .bind(crate::library::series::RESOLVER_VERSION)
        .fetch_one(&db)
        .await
        .unwrap();
        if left.0 == 0 || n == 0 {
            println!("解析系列：{resolved} 部，未解析 {}", left.0);
            break;
        }
    }
    let second = library.migrate_layout(&library_dir).await.expect("再次整理媒体库");
    let again = library.migrate_layout(&library_dir).await.expect("第三次整理");
    println!("整理媒体库：启动时 {first} 个，解析系列后 {second} 个，再跑一次 {again} 个");

    // 3. 校验：文件一个不少、登记的路径都在、没有残留的改名计划、可重复执行
    let mut problems = Vec::new();
    let disk_after = files_under(&library_dir);
    if disk_after.len() != disk_before.len() {
        problems.push(format!("磁盘文件数变了：{} → {}", disk_before.len(), disk_after.len()));
    }
    let after: BTreeMap<i64, (String, Option<i64>, Option<i64>)> =
        sqlx::query_as::<_, (i64, String, Option<i64>, Option<i64>)>("SELECT id, path, anime_id, episode FROM media_file WHERE deleted = 0")
            .fetch_all(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|(id, path, anime, ep)| (id, (path, anime, ep)))
            .collect();
    let on_disk: HashSet<&PathBuf> = disk_after.iter().collect();
    let mut moved: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (id, (old, anime, ep)) in &before {
        match after.get(id) {
            None => problems.push(format!("登记丢失：{old}")),
            Some((new, a, e)) => {
                if !on_disk.contains(&PathBuf::from(new)) {
                    problems.push(format!("登记的路径不存在：{new}"));
                }
                if (a, e) != (anime, ep) {
                    problems.push(format!("归属变了：{old} {anime:?}/{ep:?} → {a:?}/{e:?}"));
                }
                if new != old {
                    let rel = |p: &str| {
                        p.strip_prefix(library_dir.to_string_lossy().as_ref())
                            .unwrap_or(p)
                            .trim_start_matches('/')
                            .to_owned()
                    };
                    let top = rel(new).split('/').next().unwrap_or_default().to_owned();
                    moved.entry(top).or_default().push((rel(old), rel(new)));
                }
            }
        }
    }
    let pending: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM media_move").fetch_one(&db).await.unwrap();
    if pending.0 > 0 {
        problems.push(format!("还有 {} 条没完成的改名计划", pending.0));
    }
    if again > 0 {
        problems.push(format!("第三次整理还挪了 {again} 个文件：不可重复执行"));
    }
    // 剧场版都在「<剧名> 剧场版/<片名> (<年份>)/<片名> (<年份>).*」
    let films: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT m.anime_id, m.path, sr.film_title FROM media_file m JOIN anime_series sr ON sr.anime_id = m.anime_id
         WHERE sr.film_title IS NOT NULL AND m.episode = 1 AND m.missing = 0 AND m.deleted = 0",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    for (anime, path, film) in &films {
        let p = Path::new(path);
        let dir = p.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
        let stem = p.file_stem().map(|n| n.to_string_lossy().into_owned());
        let series = p
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned());
        let film = crate::library::fsutil::sanitize_component(film);
        if dir.as_deref() != Some(film.as_str()) || stem.as_deref() != Some(film.as_str()) || !series.is_some_and(|s| s.ends_with(" 剧场版")) {
            problems.push(format!("剧场版位置不对：{anime} {path}"));
        }
    }

    println!("\n== 挪动的文件（按新的顶层目录） ==");
    for (top, list) in &moved {
        println!("{top}：{} 个", list.len());
        for (old, new) in list.iter().take(3) {
            println!("    {old}\n  → {new}");
        }
    }
    println!("\n剧场版正片：{} 个已在新位置", films.len());

    // 4. 新规则下单集番（剧场版、单集 OVA）会选上哪些资源：选上即会下载
    let singles: Vec<(i64, String)> = sqlx::query_as(
        "SELECT s.id, COALESCE(NULLIF(a.name_cn, ''), a.name) FROM subscription s JOIN anime a ON a.id = s.anime_id
         WHERE a.eps = 1 AND s.status = 'active' AND s.draft = 0 ORDER BY a.air_date",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    let mut picked = Vec::new();
    for (id, name) in &singles {
        let n = subs.auto_select(&subs.get(*id).await.unwrap(), &settings).await.expect("选源");
        if n > 0 {
            let title: (String,) = sqlx::query_as("SELECT title FROM release WHERE subscription_id = ? AND status = 'selected' ORDER BY id DESC LIMIT 1")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap();
            picked.push(format!("{name}：{}", title.0));
        }
    }
    println!("\n单集番订阅 {} 个，升级后会新选上并下载 {} 个：", singles.len(), picked.len());
    for p in &picked {
        println!("  {p}");
    }

    if problems.is_empty() {
        println!("\n演练通过：{} 个登记文件、{} 个磁盘文件，无丢失、无错位", after.len(), disk_after.len());
    } else {
        println!("\n演练发现 {} 个问题：", problems.len());
        for p in problems.iter().take(50) {
            println!("  {p}");
        }
        panic!("升级演练未通过");
    }
}
