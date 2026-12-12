//! 设置持久化：以单行 JSON 存于 `app_settings` 表，便于字段演进。
//! 读取时逐字段容错：某个字段损坏或非法只回退该字段，其余设置保留。

use serde_json::{Map, Value};
use sqlx::SqlitePool;

use super::{Settings, secret};
use crate::core::{AppError, AppResult};

const SETTINGS_KEY: &str = "settings";

// Android used to persist 2 even when the user never touched the control.
// Only migrate once, so an explicit limit chosen afterwards survives restarts.
#[cfg(any(target_os = "android", test))]
async fn migrate_android_probe_limit(db: &SqlitePool) -> AppResult<()> {
    let mut tx = db.begin().await?;
    let mark = sqlx::query("INSERT OR IGNORE INTO app_settings(key, value) VALUES ('android.probeAll', '1')")
        .execute(&mut *tx)
        .await?;
    if mark.rows_affected() == 1 {
        sqlx::query(
            "UPDATE app_settings SET value = json_set(value, '$.general.probeConcurrency', 0)
             WHERE key = 'settings' AND CASE WHEN json_valid(value) THEN json_extract(value, '$.general.probeConcurrency') = 2 END",
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn load_settings(db: &SqlitePool) -> AppResult<Settings> {
    #[cfg(target_os = "android")]
    migrate_android_probe_limit(db).await?;
    let row: Option<(String,)> = sqlx::query_as("SELECT value FROM app_settings WHERE key = ?")
        .bind(SETTINGS_KEY)
        .fetch_optional(db)
        .await?;
    let Some((raw,)) = row else {
        return Ok(Settings::default());
    };
    let (mut settings, dropped) = match serde_json::from_str::<Value>(&raw) {
        Ok(stored) => {
            let (mut s, dropped) = tolerant_merge(&stored);
            migrate_legacy_site(&stored, &mut s);
            // 旧版本保存过的目录（含沿用的默认路径）继续有效：没有确认标记的视为已确认
            if stored.pointer("/storage/dirsConfirmed").is_none() {
                s.storage.dirs_confirmed = true;
            }
            (s, dropped)
        }
        Err(_) => (Settings::default(), vec!["*".to_owned()]),
    };
    if !dropped.is_empty() {
        // 保留原始内容以便诊断，不静默丢弃（代理密码先去掉）
        tracing::warn!(fields = ?dropped, "部分设置无效，已恢复为默认值；原始数据保留在 settings.corrupt");
        upsert(db, "settings.corrupt", &strip_proxy_passwords(&raw)).await?;
    }
    let (url, legacy) = secret::split_password(&settings.network.proxy_url);
    if legacy.is_some() {
        // 旧版本把密码明文存在数据库里：迁到系统凭据存储，数据库里只留不含密码的地址。
        // 凭据存储暂不可用时保留原样并告警，不阻止启动，下次启动再迁
        if let Err(e) = save_settings(db, &settings).await {
            tracing::warn!(error = %e, "代理密码迁移到系统凭据存储失败，下次启动重试");
        }
    } else if let Some(pw) = secret::load_proxy_password() {
        settings.network.proxy_url = secret::with_password(&url, &pw);
    }
    if let Some(stored) = secret::load_notification_secrets() {
        secret::restore_notification_secrets(&mut settings, &stored);
    }
    Ok(settings)
}

/// 旧版本只有一个番剧页型站点地址（`mikanBaseUrl`）：没有资源站列表时转成一个资源站，升级后照常订阅
fn migrate_legacy_site(stored: &Value, settings: &mut Settings) {
    if stored.pointer("/subscription/sites").is_some() {
        return;
    }
    if let Some(url) = stored.pointer("/subscription/mikanBaseUrl").and_then(Value::as_str) {
        let url = url.trim().trim_end_matches('/');
        let origin = url::Url::parse(url).map(|u| u.origin().ascii_serialization()).unwrap_or_default();
        if let Ok(Some(mut site)) = crate::providers::sites::recognize(&format!("{origin}/Home/")) {
            // 保留镜像地址里的路径前缀
            site.url = url.to_owned();
            settings.subscription.sites.push(site);
        }
    }
    // 旧版的来源取值（站点代号）已不存在，回到全部资源站
    if !settings.subscription.sites.iter().any(|s| s.id == settings.subscription.source) {
        settings.subscription.source = crate::providers::sites::ALL.to_owned();
    }
}

/// 保存设置：代理密码与通知凭据写入系统凭据存储，数据库里不含这些值
pub async fn save_settings(db: &SqlitePool, settings: &Settings) -> AppResult<()> {
    let (url, password) = secret::split_password(&settings.network.proxy_url);
    match &password {
        Some(pw) => secret::store_proxy_password(Some(pw))?,
        None => {
            if let Err(e) = secret::store_proxy_password(None) {
                tracing::debug!(error = %e, "清除代理密码失败");
            }
        }
    }
    let mut stored = settings.clone();
    stored.network.proxy_url = url;
    match secret::take_notification_secrets(&mut stored) {
        Some(blob) => secret::store_notification_secrets(Some(&blob))?,
        None => {
            if let Err(e) = secret::store_notification_secrets(None) {
                tracing::debug!(error = %e, "清除通知凭据失败");
            }
        }
    }
    upsert(db, SETTINGS_KEY, &serde_json::to_string(&stored)?).await
}

/// 备份导入沿用本机凭据。把设置快照与其他导入数据放进同一事务。
pub async fn save_imported_settings(tx: &mut sqlx::SqliteConnection, settings: &Settings) -> AppResult<()> {
    let mut stored = settings.clone();
    stored.network.proxy_url = secret::split_password(&stored.network.proxy_url).0;
    secret::take_notification_secrets(&mut stored);
    upsert(tx, SETTINGS_KEY, &serde_json::to_string(&stored)?).await
}

/// 原始设置文本里出现的代理地址去掉密码（诊断副本用）
fn strip_proxy_passwords(raw: &str) -> String {
    match serde_json::from_str::<Value>(raw) {
        Ok(mut v) => {
            if let Some(url) = v.pointer_mut("/network/proxyUrl")
                && let Some(s) = url.as_str()
            {
                *url = Value::String(secret::split_password(s).0);
            }
            v.to_string()
        }
        Err(_) => raw.to_owned(),
    }
}

async fn upsert<'a>(db: impl sqlx::Executor<'a, Database = sqlx::Sqlite>, key: &str, value: &str) -> AppResult<()> {
    sqlx::query("INSERT INTO app_settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP")
        .bind(key)
        .bind(value)
        .execute(db)
        .await?;
    Ok(())
}

/// 以默认值为底，逐个字段合入已保存的值；无法解析或校验失败的字段保持默认。
/// 返回合并结果与被丢弃的字段路径。
pub fn tolerant_merge(stored: &Value) -> (Settings, Vec<String>) {
    let mut base = serde_json::to_value(Settings::default()).unwrap_or(Value::Null);
    let mut dropped = Vec::new();
    let Some(sections) = stored.as_object() else {
        // `null`、`[]` 等非对象内容整体无效，同样要保留原始数据
        return (Settings::default(), vec!["*".to_owned()]);
    };
    {
        for (section, fields) in sections {
            let Some(fields) = fields.as_object() else {
                dropped.push(section.clone());
                continue;
            };
            // 先整体合入一个分区：有联合校验的字段（如下载目录与媒体库不能重叠）要一起看，
            // 逐个合入时会拿新值和另一个字段的默认值比较，误判合法的组合
            let mut whole = base.clone();
            if let Some(obj) = whole.get_mut(section).and_then(Value::as_object_mut) {
                for (key, value) in fields {
                    obj.insert(key.clone(), value.clone());
                }
                let valid = serde_json::from_value::<Settings>(whole.clone()).is_ok_and(|s| fields.keys().all(|k| field_valid(&s, &format!("{section}.{k}"))));
                if valid {
                    base = whole;
                    continue;
                }
            }
            for (key, value) in fields {
                let mut candidate = base.clone();
                if let Some(obj) = candidate.get_mut(section).and_then(Value::as_object_mut) {
                    obj.insert(key.clone(), value.clone());
                } else {
                    continue; // 未知分区：忽略
                }
                let ok = serde_json::from_value::<Settings>(candidate.clone()).is_ok_and(|s| field_valid(&s, &format!("{section}.{key}")));
                if ok {
                    base = candidate;
                } else {
                    dropped.push(format!("{section}.{key}"));
                }
            }
        }
    }
    (serde_json::from_value(base).unwrap_or_default(), dropped)
}

fn field_valid(s: &Settings, field: &str) -> bool {
    match s.validate() {
        Ok(()) => true,
        Err(AppError::Validation { field: f, .. }) => f != field,
        Err(_) => false,
    }
}

/// 将局部修改（`{ "general": { "theme": "light" } }`）合入当前设置。
/// 只允许修改已有分区与字段，未知键视为错误。
pub fn apply_patch(current: &Settings, patch: &Value) -> AppResult<Settings> {
    let mut base = serde_json::to_value(current)?;
    let patch = patch
        .as_object()
        .ok_or_else(|| AppError::validation_t("settings", "settingsFormat", &[], "设置格式无效"))?;
    for (section, fields) in patch {
        let target: &mut Map<String, Value> = base
            .get_mut(section)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| AppError::validation_t(section.clone(), "settingsSection", &[], "未知的设置分区"))?;
        let fields = fields
            .as_object()
            .ok_or_else(|| AppError::validation_t(section.clone(), "settingsFormat", &[], "设置格式无效"))?;
        for (key, value) in fields {
            if !target.contains_key(key) {
                return Err(AppError::validation_t(format!("{section}.{key}"), "settingsKey", &[], "未知的设置项"));
            }
            target.insert(key.clone(), value.clone());
        }
    }
    serde_json::from_value::<Settings>(base)
        .map_err(|e| AppError::validation_t("settings", "settingsValue", &[("detail", e.to_string())], format!("设置值无效：{e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Theme;
    use serde_json::json;

    #[tokio::test]
    async fn android_migrates_only_the_old_probe_default_once() {
        for (old, expected) in [(2, 0), (5, 5), (10, 10), (0, 0)] {
            let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
            sqlx::query("CREATE TABLE app_settings(key TEXT PRIMARY KEY, value TEXT, updated_at TEXT)")
                .execute(&db)
                .await
                .unwrap();
            let save = |n| json!({"general":{"probeConcurrency":n, "autoProbe":false}}).to_string();
            for (value, limit) in [(old, expected), (2, 2)] {
                upsert(&db, SETTINGS_KEY, &save(value)).await.unwrap();
                migrate_android_probe_limit(&db).await.unwrap();
                let raw: String = sqlx::query_scalar("SELECT value FROM app_settings WHERE key='settings'")
                    .fetch_one(&db)
                    .await
                    .unwrap();
                assert_eq!(raw, save(limit));
            }
        }
    }

    #[test]
    fn keeps_valid_fields_when_others_are_broken() {
        let stored = json!({
            "general": { "theme": "light", "language": "klingon" },
            "subscription": { "refreshIntervalMinutes": 1, "preferredResolution": "720p" },
            "unknown": { "x": 1 }
        });
        let (s, dropped) = tolerant_merge(&stored);
        assert_eq!(s.general.theme, Theme::Light, "有效字段保留");
        assert_eq!(s.subscription.preferred_resolution, crate::config::Resolution::P720);
        assert_eq!(s.subscription.refresh_interval_minutes, 30, "非法值回退默认");
        assert!(dropped.contains(&"general.language".to_owned()));
        assert!(dropped.contains(&"subscription.refreshIntervalMinutes".to_owned()));
    }

    #[test]
    fn migrates_legacy_page_site_and_validates_sites() {
        let stored = json!({ "subscription": { "source": "old-id", "mikanBaseUrl": "https://a.example.invalid/mirror/" } });
        let (mut s, _) = tolerant_merge(&stored);
        migrate_legacy_site(&stored, &mut s);
        assert_eq!(s.subscription.sites.len(), 1);
        assert_eq!(s.subscription.sites[0].url, "https://a.example.invalid/mirror");
        assert_eq!(s.subscription.source, "all", "加载时就回到全部资源站");
        // 选中的站点不存在时回到全部资源站
        let s = s.normalized().expect("valid");
        assert_eq!(s.subscription.source, "all");
        assert_eq!(s.subscription.selected_sites().len(), 1);
        // 已有资源站列表（哪怕为空）时不再迁移
        let stored = json!({ "subscription": { "sites": [], "mikanBaseUrl": "https://a.example.invalid" } });
        let (mut s, _) = tolerant_merge(&stored);
        migrate_legacy_site(&stored, &mut s);
        assert!(s.subscription.sites.is_empty());

        let mut bad = Settings::default();
        bad.subscription.sites.push(
            crate::providers::sites::recognize("https://b.example.invalid/rss.xml?keyword=x")
                .expect("ok")
                .expect("site"),
        );
        bad.subscription.sites[0].url = "https://b.example.invalid/rss.xml".into();
        assert!(bad.clone().normalized().is_err(), "搜索型地址缺少番名占位符");
        bad.subscription.sites[0].url = "https://b.example.invalid/rss.xml?keyword={keyword}".into();
        bad.subscription.sites.push(bad.subscription.sites[0].clone());
        assert!(bad.normalized().is_err(), "重复添加");
    }

    #[test]
    fn storage_dirs_are_validated_together() {
        let d = Settings::default();
        // 下载目录挪到默认媒体库下、媒体库改成原默认下载目录：组合合法，逐字段比较会和默认值误判重叠
        let stored = json!({ "storage": {
            "downloadDir": d.storage.library_dir.join("dl"),
            "libraryDir": d.storage.download_dir
        }});
        let (s, dropped) = tolerant_merge(&stored);
        assert!(dropped.is_empty(), "{dropped:?}");
        assert_eq!(s.storage.library_dir, d.storage.download_dir);
        assert_eq!(s.storage.download_dir, d.storage.library_dir.join("dl"));
        let (_, dropped) = tolerant_merge(&json!(null));
        assert_eq!(dropped, vec!["*".to_owned()]);
    }

    #[test]
    fn patch_merges_and_rejects_unknown_keys() {
        let cur = Settings::default();
        let s = apply_patch(&cur, &json!({ "general": { "theme": "light" } })).expect("patch");
        assert_eq!(s.general.theme, Theme::Light);
        assert!(s.general.minimize_to_tray, "未修改的字段保持不变");
        assert!(apply_patch(&cur, &json!({ "general": { "nope": 1 } })).is_err());
        assert!(apply_patch(&cur, &json!({ "general": { "theme": "neon" } })).is_err());
    }
}
