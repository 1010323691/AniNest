//! 代理密码、通知渠道令牌等敏感凭据放在系统安全存储（macOS 钥匙串、Windows 凭据管理器），不写入 SQLite，
//! 也不经 IPC 回传给界面（界面只看到掩码）。

use url::Url;

use super::Settings;

/// 界面上代替真实密码显示的掩码；提交回来仍是掩码时表示「密码不变」
pub const MASK: &str = "********";

/// 拆出代理地址里的密码：返回（不含密码的地址, 密码）
pub fn split_password(proxy_url: &str) -> (String, Option<String>) {
    let Ok(mut url) = Url::parse(proxy_url) else {
        return (proxy_url.to_owned(), None);
    };
    let Some(pw) = url.password().map(str::to_owned) else {
        return (proxy_url.to_owned(), None);
    };
    if url.set_password(None).is_err() {
        return (proxy_url.to_owned(), None);
    }
    (url.to_string(), Some(pw))
}

/// 把密码放回代理地址（地址里有用户名、还没有密码时）
pub fn with_password(proxy_url: &str, password: &str) -> String {
    let Ok(mut url) = Url::parse(proxy_url) else { return proxy_url.to_owned() };
    if url.username().is_empty() || url.password().is_some() || url.set_password(Some(password)).is_err() {
        return proxy_url.to_owned();
    }
    url.to_string()
}

/// 给界面的副本：代理密码、通知凭据换成掩码
pub fn redacted(settings: &Settings) -> Settings {
    let mut s = settings.clone();
    let (url, pw) = split_password(&s.network.proxy_url);
    if pw.is_some() {
        s.network.proxy_url = with_password(&url, MASK);
    }
    for (_, v) in notification_secrets(&mut s) {
        if !v.is_empty() {
            *v = MASK.to_owned();
        }
    }
    s
}

/// 通知渠道里的凭据字段：（存储用的键，字段）
fn notification_secrets(s: &mut Settings) -> [(&'static str, &mut String); 2] {
    let n = &mut s.notification;
    [("telegramBotToken", &mut n.telegram.bot_token), ("barkDeviceKey", &mut n.bark.device_key)]
}

/// 界面提交的通知凭据仍是掩码时，换回当前真实值
pub fn unmask_notification(submitted: &mut Settings, current: &Settings) {
    let mut current = current.clone();
    let real: Vec<String> = notification_secrets(&mut current).into_iter().map(|(_, v)| v.clone()).collect();
    for ((_, v), real) in notification_secrets(submitted).into_iter().zip(real) {
        if v == MASK {
            *v = real;
        }
    }
}

/// 取出通知凭据（设置里清空），返回 JSON 文本；没有任何凭据时为 `None`
pub fn take_notification_secrets(s: &mut Settings) -> Option<String> {
    let mut map = serde_json::Map::new();
    for (key, v) in notification_secrets(s) {
        if !v.is_empty() {
            map.insert(key.to_owned(), serde_json::Value::String(std::mem::take(v)));
        }
    }
    (!map.is_empty()).then(|| serde_json::Value::Object(map).to_string())
}

/// 把存储里的通知凭据填回设置（设置里已有值的字段不动）
pub fn restore_notification_secrets(s: &mut Settings, stored: &str) {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str(stored) else {
        return;
    };
    for (key, v) in notification_secrets(s) {
        if let (true, Some(val)) = (v.is_empty(), map.get(key).and_then(|x| x.as_str())) {
            *v = val.to_owned();
        }
    }
}

/// 界面提交的代理地址里密码仍是掩码时，换回当前真实密码
pub fn unmask(submitted: &str, current: &str) -> String {
    match (split_password(submitted), split_password(current)) {
        ((url, Some(pw)), (_, Some(real))) if pw == MASK => with_password(&url, &real),
        _ => submitted.to_owned(),
    }
}

const PROXY_ACCOUNT: &str = "proxy-password";
const NOTIFICATION_ACCOUNT: &str = "notification-secrets";
const CLOUD_SESSION_ACCOUNT: &str = "cloud-session";

#[cfg(all(feature = "desktop", not(target_os = "android")))]
fn remote_session_account(profile_id: &str) -> String {
    format!("remote:{profile_id}:session")
}

pub fn load_proxy_password() -> Option<String> {
    store::get(PROXY_ACCOUNT)
}

pub fn store_proxy_password(password: Option<&str>) -> crate::core::AppResult<()> {
    store::set(PROXY_ACCOUNT, password).map_err(|e| crate::core::AppError::Platform(format!("无法写入系统凭据存储：{e}")))
}

pub fn load_notification_secrets() -> Option<String> {
    store::get(NOTIFICATION_ACCOUNT)
}

pub fn store_notification_secrets(secrets: Option<&str>) -> crate::core::AppResult<()> {
    store::set(NOTIFICATION_ACCOUNT, secrets).map_err(|e| crate::core::AppError::Platform(format!("无法写入系统凭据存储：{e}")))
}

/// AniNest 云服务登录令牌（桌面本地版，见 `cloud.rs`）
pub fn load_cloud_session() -> Option<String> {
    store::get(CLOUD_SESSION_ACCOUNT)
}

pub fn store_cloud_session(token: Option<&str>) -> crate::core::AppResult<()> {
    store::set(CLOUD_SESSION_ACCOUNT, token).map_err(|e| crate::core::AppError::Platform(format!("无法写入系统凭据存储：{e}")))
}

/// 远程客户端会话令牌：按连接配置 ID 独立存储于系统钥匙串，与本地模式凭据严格隔离
#[cfg(all(feature = "desktop", not(target_os = "android")))]
pub fn load_remote_session(profile_id: &str) -> Option<String> {
    store::get(&remote_session_account(profile_id))
}

#[cfg(all(feature = "desktop", not(target_os = "android")))]
pub fn store_remote_session(profile_id: &str, token: Option<&str>) -> crate::core::AppResult<()> {
    store::set(&remote_session_account(profile_id), token).map_err(|e| crate::core::AppError::Platform(format!("无法写入系统凭据存储：{e}")))
}

#[cfg(all(not(test), feature = "desktop", not(target_os = "android")))]
mod store {
    const SERVICE: &str = "AniNest";

    fn entry(account: &str) -> keyring::Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, account)
    }

    pub fn get(account: &str) -> Option<String> {
        entry(account).and_then(|e| e.get_password()).ok()
    }

    pub fn set(account: &str, password: Option<&str>) -> keyring::Result<()> {
        let e = entry(account)?;
        match password {
            Some(p) => e.set_password(p),
            None => match e.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(err) => Err(err),
            },
        }
    }
}

/// 服务端版（NAS / Docker）没有系统钥匙串：凭据单独存在数据目录的 `config/<名称>`（如 `config/proxy-password`，仅属主可读），
/// 仍不写入数据库、不回传界面
#[cfg(all(not(test), not(all(feature = "desktop", not(target_os = "android")))))]
mod store {
    use std::path::PathBuf;

    fn file(account: &str) -> Option<PathBuf> {
        crate::core::paths::AppPaths::resolve().ok().map(|p| p.config.join(account))
    }

    pub fn get(account: &str) -> Option<String> {
        std::fs::read_to_string(file(account)?).ok().filter(|s| !s.is_empty())
    }

    pub fn set(account: &str, password: Option<&str>) -> std::io::Result<()> {
        let path = file(account).ok_or_else(|| std::io::Error::other("无法定位数据目录"))?;
        match password {
            Some(p) => {
                #[cfg(unix)]
                {
                    use std::io::Write;
                    use std::os::unix::fs::OpenOptionsExt;
                    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&path)?;
                    f.write_all(p.as_bytes())
                }
                #[cfg(not(unix))]
                std::fs::write(&path, p)
            }
            None => match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        }
    }
}

/// 测试中不碰真实钥匙串
#[cfg(test)]
mod store {
    use std::collections::HashMap;
    use std::sync::Mutex;

    static MEM: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

    pub fn get(account: &str) -> Option<String> {
        MEM.lock().ok().and_then(|g| g.as_ref().and_then(|m| m.get(account).cloned()))
    }

    pub fn set(account: &str, password: Option<&str>) -> Result<(), String> {
        let mut g = MEM.lock().map_err(|e| e.to_string())?;
        let m = g.get_or_insert_with(HashMap::new);
        match password {
            Some(p) => m.insert(account.to_owned(), p.to_owned()),
            None => m.remove(account),
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_masks_and_restores_passwords() {
        let (url, pw) = split_password("socks5h://user:p%40ss@127.0.0.1:7890");
        assert_eq!(url, "socks5h://user@127.0.0.1:7890");
        assert_eq!(pw.as_deref(), Some("p%40ss"));
        assert_eq!(with_password(&url, "p%40ss"), "socks5h://user:p%40ss@127.0.0.1:7890");
        let mut s = Settings::default();
        s.network.proxy_url = "http://u:secret@proxy.lan:8080".into();
        let shown = redacted(&s).network.proxy_url;
        assert!(!shown.contains("secret"));
        assert_eq!(unmask(&shown, &s.network.proxy_url), "http://u:secret@proxy.lan:8080/");
        assert_eq!(unmask("http://u:new@proxy.lan:8080", &s.network.proxy_url), "http://u:new@proxy.lan:8080");
        assert_eq!(split_password("socks5://127.0.0.1:1080").1, None);
    }

    #[test]
    fn notification_secrets_are_masked_moved_and_restored() {
        let mut s = Settings::default();
        s.notification.telegram.bot_token = "123:abc".into();
        let shown = redacted(&s);
        assert_eq!(shown.notification.telegram.bot_token, MASK);
        assert_eq!(shown.notification.bark.device_key, "", "空值不加掩码");

        let mut submitted = shown.clone();
        submitted.notification.bark.device_key = "newkey".into();
        unmask_notification(&mut submitted, &s);
        assert_eq!(submitted.notification.telegram.bot_token, "123:abc");
        assert_eq!(submitted.notification.bark.device_key, "newkey");

        let mut stored = submitted.clone();
        let blob = take_notification_secrets(&mut stored).expect("有凭据");
        assert_eq!(stored.notification.telegram.bot_token, "");
        assert!(!serde_json::to_string(&stored).unwrap().contains("abc"));
        restore_notification_secrets(&mut stored, &blob);
        assert_eq!(stored, submitted);
        assert_eq!(take_notification_secrets(&mut Settings::default()), None);
    }
}
