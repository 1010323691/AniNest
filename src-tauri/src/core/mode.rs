//! 桌面端双运行模式引导配置（`app-mode.json`）。
//!
//! 职责：
//! - 保存运行模式（`local` / `remote`）、远程服务端连接配置列表（不含敏感凭据）、以及应用级共享偏好（主题、语言、托盘、开机自启）。
//! - 老用户升级兼容：不存在 `app-mode.json` 但已存在 `database/aninest.db` 时，自动默认为 `local` 并保留全部本地数据。
//! - 全新安装：不存在 `app-mode.json` 且不存在 `database/aninest.db` 时，保持 `run_mode = None`（待选择模式），不提前创建本地数据库。
//! - 原子落盘与备份回滚：先写 `.tmp` 再替换，同时保留 `.bak`，异常时可安全恢复。

use std::path::Path;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::config::{Language, Theme};
use crate::core::paths::AppPaths;
use crate::core::{AppError, AppResult};

pub const CURRENT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    Local,
    Remote,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProfile {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub last_connected_at: Option<i64>,
}

/// 应用级通用偏好：独立于业务数据库，本地模式与远程模式共享。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ClientPrefs {
    pub language: Language,
    pub theme: Theme,
    pub launch_at_login: bool,
    pub minimize_to_tray: bool,
}

impl Default for ClientPrefs {
    fn default() -> Self {
        Self {
            language: Language::ZhCn,
            theme: Theme::System,
            launch_at_login: false,
            minimize_to_tray: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BootstrapConfig {
    pub schema_version: u32,
    /// `None` 表示全新安装尚未选择模式；已选择后为 `Some(Local | Remote)`
    pub run_mode: Option<RunMode>,
    pub active_profile_id: Option<String>,
    pub profiles: Vec<RemoteProfile>,
    pub prefs: ClientPrefs,
}

impl Default for BootstrapConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            run_mode: None,
            active_profile_id: None,
            profiles: Vec::new(),
            prefs: ClientPrefs::default(),
        }
    }
}

/// 校验并规范化远程服务端 URL：
/// - 仅允许 `http://` 与 `https://`
/// - 必须包含有效主机名（支持 IPv4、IPv6、域名、自定义端口与反向代理路径）
/// - 禁止内嵌用户名/密码、查询参数或锚点
/// - 去除末尾多余斜杠
pub fn normalize_server_url(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::validation_t("url", "remoteUrlInvalid", &[], "请填写服务端地址"));
    }
    let url =
        Url::parse(trimmed).map_err(|_| AppError::validation_t("url", "remoteUrlInvalid", &[], "服务端地址格式无效，请输入完整的 http:// 或 https:// 地址"))?;
    match url.scheme() {
        "http" | "https" => {}
        _ => {
            return Err(AppError::validation_t("url", "remoteUrlScheme", &[], "仅支持 http:// 或 https:// 协议"));
        }
    }
    if url.host_str().is_none() {
        return Err(AppError::validation_t("url", "remoteUrlInvalid", &[], "服务端地址缺少主机名"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AppError::validation_t("url", "remoteUrlNoCredentials", &[], "服务端地址中不能包含用户名或密码"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(AppError::validation_t("url", "remoteUrlInvalid", &[], "服务端地址不能包含查询参数或锚点"));
    }
    let mut normalized = url.to_string();
    while normalized.ends_with('/') {
        normalized.pop();
    }
    Ok(normalized)
}

/// 生成唯一远程配置 ID（时间戳 + 随机数）
pub fn generate_profile_id() -> String {
    let ts = chrono::Utc::now().timestamp_millis();
    let mut rand = [0u8; 4];
    #[cfg(feature = "media")]
    let _ = getrandom::fill(&mut rand);
    let hex: String = rand.iter().map(|b| format!("{b:02x}")).collect();
    format!("srv-{ts}-{hex}")
}

impl BootstrapConfig {
    /// 加载引导配置；若文件不存在，则根据是否存在旧版数据库判断是否老用户升级。
    pub fn load_or_detect(paths: &AppPaths) -> AppResult<Self> {
        let file = paths.bootstrap_file();
        if file.is_file() {
            let raw = std::fs::read_to_string(&file)?;
            let mut cfg: Self = serde_json::from_str(&raw).map_err(|e| AppError::Platform(format!("读取运行模式配置失败：{e}")))?;
            if cfg.schema_version == 0 {
                cfg.schema_version = CURRENT_SCHEMA_VERSION;
            }
            cfg.repair_active_profile();
            return Ok(cfg);
        }
        // 旧版升级检测：已有本地数据库时自动保留本地模式，不打扰老用户，也不动任何旧数据
        if paths.database_file().is_file() {
            let cfg = Self {
                schema_version: CURRENT_SCHEMA_VERSION,
                run_mode: Some(RunMode::Local),
                ..Self::default()
            };
            cfg.save_atomic(&file)?;
            return Ok(cfg);
        }
        // 全新安装：不写文件、不建库，等待用户选择运行模式
        Ok(Self::default())
    }

    /// 确保 `active_profile_id` 始终指向有效配置（若原配置被删则清空或回退到首个）
    pub fn repair_active_profile(&mut self) {
        if let Some(id) = &self.active_profile_id {
            if !self.profiles.iter().any(|p| &p.id == id) {
                self.active_profile_id = self.profiles.first().map(|p| p.id.clone());
            }
        }
    }

    pub fn active_profile(&self) -> Option<&RemoteProfile> {
        let id = self.active_profile_id.as_deref()?;
        self.profiles.iter().find(|p| p.id == id)
    }

    /// 新增或更新远程连接配置（校验名称与 URL）
    pub fn upsert_profile(&mut self, id: Option<String>, name: String, url: String) -> AppResult<RemoteProfile> {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err(AppError::validation_t("name", "remoteNameEmpty", &[], "请填写服务端名称"));
        }
        if name.chars().count() > 64 {
            return Err(AppError::validation_t("name", "remoteNameTooLong", &[], "名称不能超过 64 个字符"));
        }
        let url = normalize_server_url(&url)?;
        if let Some(existing_id) = id.filter(|s| !s.trim().is_empty()) {
            if let Some(existing) = self.profiles.iter_mut().find(|p| p.id == existing_id) {
                existing.name = name;
                existing.url = url;
                return Ok(existing.clone());
            }
        }
        let profile = RemoteProfile {
            id: generate_profile_id(),
            name,
            url,
            last_connected_at: None,
        };
        if self.active_profile_id.is_none() {
            self.active_profile_id = Some(profile.id.clone());
        }
        self.profiles.push(profile.clone());
        Ok(profile)
    }

    pub fn delete_profile(&mut self, id: &str) -> bool {
        let before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        if self.profiles.len() == before {
            return false;
        }
        self.repair_active_profile();
        true
    }

    /// 原子写入配置文件：先保留 `.bak`，再写 `.tmp` 并原子重命名替换。
    pub fn save_atomic(&self, path: &Path) -> AppResult<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let backup = path.with_extension("json.bak");
        if path.is_file() {
            let _ = std::fs::copy(path, &backup);
        }
        let tmp = path.with_extension("json.tmp");
        let content = serde_json::to_string_pretty(self)?;
        if let Err(e) = std::fs::write(&tmp, content) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        // Windows 上 rename 不能直接覆盖已存在文件时先处理，Unix 上 rename 原子覆盖
        #[cfg(windows)]
        if path.exists() {
            if let Err(e) = std::fs::remove_file(path) {
                let _ = std::fs::remove_file(&tmp);
                return Err(e.into());
            }
        }
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            if backup.is_file() && !path.is_file() {
                let _ = std::fs::copy(&backup, path);
            }
            return Err(e.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_validates_server_urls() {
        assert_eq!(normalize_server_url("http://192.168.1.10:8686/").unwrap(), "http://192.168.1.10:8686");
        assert_eq!(
            normalize_server_url("https://anime.example.com/aninest///").unwrap(),
            "https://anime.example.com/aninest"
        );
        assert_eq!(normalize_server_url("http://[::1]:8686").unwrap(), "http://[::1]:8686");
        assert!(normalize_server_url("").is_err());
        assert!(normalize_server_url("ftp://nas:21").is_err());
        assert!(normalize_server_url("http://user:pass@nas:8686").is_err());
        assert!(normalize_server_url("http://nas:8686?a=1").is_err());
    }

    #[test]
    fn fresh_install_enters_pending_and_legacy_upgrades_to_local() {
        let fresh = tempfile::tempdir().unwrap();
        let fresh_paths = AppPaths::from_root(fresh.path());
        let cfg = BootstrapConfig::load_or_detect(&fresh_paths).unwrap();
        assert_eq!(cfg.run_mode, None, "全新安装应等待选择模式");
        assert!(!fresh_paths.database_file().exists(), "全新安装不得提前创建数据库");
        assert!(!fresh_paths.bootstrap_file().exists(), "未选择模式前不写配置文件");

        let legacy = tempfile::tempdir().unwrap();
        let legacy_paths = AppPaths::from_root(legacy.path());
        std::fs::create_dir_all(&legacy_paths.database).unwrap();
        std::fs::write(legacy_paths.database_file(), b"sqlite-placeholder").unwrap();
        let cfg = BootstrapConfig::load_or_detect(&legacy_paths).unwrap();
        assert_eq!(cfg.run_mode, Some(RunMode::Local), "老用户升级默认保留本地模式");
        assert!(legacy_paths.bootstrap_file().is_file(), "自动写入 app-mode.json");
    }

    #[test]
    fn profile_crud_and_atomic_persistence() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path());
        let mut cfg = BootstrapConfig::default();
        let p1 = cfg.upsert_profile(None, "家里 NAS".into(), "https://nas.local:8686/".into()).unwrap();
        assert_eq!(p1.url, "https://nas.local:8686");
        assert_eq!(cfg.active_profile_id.as_deref(), Some(p1.id.as_str()));

        let p2 = cfg.upsert_profile(None, "备用".into(), "http://10.0.0.5:8686".into()).unwrap();
        cfg.run_mode = Some(RunMode::Remote);
        cfg.save_atomic(&paths.bootstrap_file()).unwrap();

        let loaded = BootstrapConfig::load_or_detect(&paths).unwrap();
        assert_eq!(loaded.run_mode, Some(RunMode::Remote));
        assert_eq!(loaded.profiles.len(), 2);

        let mut loaded = loaded;
        assert!(loaded.delete_profile(&p1.id));
        assert_eq!(loaded.active_profile_id.as_deref(), Some(p2.id.as_str()));
    }
}
