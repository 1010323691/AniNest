//! 代理密码等敏感凭据放在系统安全存储（macOS 钥匙串、Windows 凭据管理器），不写入 SQLite，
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

/// 给界面的副本：代理密码换成掩码
pub fn redacted(settings: &Settings) -> Settings {
    let mut s = settings.clone();
    let (url, pw) = split_password(&s.network.proxy_url);
    if pw.is_some() {
        s.network.proxy_url = with_password(&url, MASK);
    }
    s
}

/// 界面提交的代理地址里密码仍是掩码时，换回当前真实密码
pub fn unmask(submitted: &str, current: &str) -> String {
    match (split_password(submitted), split_password(current)) {
        ((url, Some(pw)), (_, Some(real))) if pw == MASK => with_password(&url, &real),
        _ => submitted.to_owned(),
    }
}

pub fn load_proxy_password() -> Option<String> {
    store::get()
}

pub fn store_proxy_password(password: Option<&str>) -> crate::core::AppResult<()> {
    store::set(password).map_err(|e| crate::core::AppError::Platform(format!("无法写入系统凭据存储：{e}")))
}

#[cfg(all(not(test), feature = "desktop"))]
mod store {
    const SERVICE: &str = "AniNest";
    const PROXY_ACCOUNT: &str = "proxy-password";

    fn entry() -> keyring::Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, PROXY_ACCOUNT)
    }

    pub fn get() -> Option<String> {
        entry().and_then(|e| e.get_password()).ok()
    }

    pub fn set(password: Option<&str>) -> keyring::Result<()> {
        let e = entry()?;
        match password {
            Some(p) => e.set_password(p),
            None => match e.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(err) => Err(err),
            },
        }
    }
}

/// 服务端版（NAS / Docker）没有系统钥匙串：密码单独存在数据目录的 `config/proxy-password`（仅属主可读），
/// 仍不写入数据库、不回传界面
#[cfg(all(not(test), not(feature = "desktop")))]
mod store {
    use std::path::PathBuf;

    fn file() -> Option<PathBuf> {
        crate::core::paths::AppPaths::resolve().ok().map(|p| p.config.join("proxy-password"))
    }

    pub fn get() -> Option<String> {
        std::fs::read_to_string(file()?).ok().filter(|s| !s.is_empty())
    }

    pub fn set(password: Option<&str>) -> std::io::Result<()> {
        let path = file().ok_or_else(|| std::io::Error::other("无法定位数据目录"))?;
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
    use std::sync::Mutex;

    static MEM: Mutex<Option<String>> = Mutex::new(None);

    pub fn get() -> Option<String> {
        MEM.lock().ok().and_then(|g| g.clone())
    }

    pub fn set(password: Option<&str>) -> Result<(), String> {
        *MEM.lock().map_err(|e| e.to_string())? = password.map(str::to_owned);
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
}
