//! 本地模式文件系统与路径隔离校验。
//!
//! 防止本地模式误用 Docker 服务端容器路径、网络共享目录（SMB/NFS/UNC/映射网络盘）、
//! 指向网络共享的符号链接，或写入远程客户端专属目录（`<data_root>/remote`）。

use std::path::{Path, PathBuf};

use crate::core::{AppError, AppResult};

/// 校验本地模式下的业务存储路径（下载目录、媒体库目录、本地导入目录）。
///
/// 规则：
/// 1. 必须是本机规范绝对路径（拒绝空路径、相对路径、跨平台容器路径如 Windows 上的 `/data/...`）。
/// 2. 禁止落入远程客户端隔离目录（`<data_root>/remote`）。
/// 3. 禁止网络共享/NAS 挂载目录（Windows UNC / `DRIVE_REMOTE`，macOS 非 `MNT_LOCAL` 或 SMB/NFS/AFP/WebDAV/FUSE）。
/// 4. 解析符号链接到真实路径后再校验，防止通过本地软链接穿透到 NAS 挂载盘。
/// 5. 对无法可靠确认本地文件系统归属的路径采取拒绝策略。
pub fn validate_local_business_path(field: &str, path: &Path, data_root: &Path) -> AppResult<()> {
    let raw = path.to_string_lossy();
    if raw.trim().is_empty() {
        return Err(AppError::validation_t(field, "dirEmpty", &[], "请选择有效目录"));
    }

    #[cfg(windows)]
    {
        // Windows 上拒绝 POSIX 风格容器路径（如 /data/Anime）和 UNC 网络共享路径（\\server\share）
        if raw.starts_with('/') {
            return Err(AppError::validation_t(
                field,
                "localPathRemoteForbidden",
                &[],
                "本地模式不支持容器或网络路径，请选择本机磁盘目录",
            ));
        }
        if is_windows_unc(&raw) {
            return Err(AppError::validation_t(
                field,
                "localPathNetworkForbidden",
                &[],
                "本地模式禁止使用网络共享或 NAS 挂载目录，请改用远程客户端模式连接服务端",
            ));
        }
    }

    if !path.is_absolute() {
        return Err(AppError::validation_t(field, "dirNotAbsolute", &[], "路径必须是绝对路径"));
    }

    // 定位最近已存在父目录并 canonicalize（解析符号链接），再把尚不存在的尾部路径段归一化拼回
    let (resolved_existing, full_normalized) = resolve_normalized_path(path).ok_or_else(|| {
        AppError::validation_t(
            field,
            "localPathUnverifiable",
            &[],
            "无法确认该路径属于本机文件系统，请选择已存在的本机磁盘目录",
        )
    })?;

    // 禁止指向远程客户端隔离目录（即使 <data_root>/remote 尚未创建也能准确拦截）
    let remote_root = data_root.join("remote");
    let remote_norm = resolve_normalized_path(&remote_root).map(|(_, full)| full).unwrap_or(remote_root);
    if full_normalized == remote_norm || full_normalized.starts_with(&remote_norm) {
        return Err(AppError::validation_t(
            field,
            "localPathRemoteDirForbidden",
            &[],
            "本地模式不能使用远程客户端数据目录",
        ));
    }

    // 检查底层文件系统是否为本地磁盘（解析符号链接后的真实已存在目录）
    verify_local_filesystem(field, &resolved_existing)?;
    Ok(())
}

/// 向上查找最近的已存在目录并 `canonicalize`（解析符号链接），返回 `(已存在真实祖先, 拼回并归一化尾部段后的完整路径)`
fn resolve_normalized_path(path: &Path) -> Option<(PathBuf, PathBuf)> {
    use std::path::Component;

    let mut cur = path.to_path_buf();
    let mut tail: Vec<Option<std::ffi::OsString>> = Vec::new();
    let existing = loop {
        if cur.exists() {
            break std::fs::canonicalize(&cur).ok()?;
        }
        let last = cur.components().next_back()?;
        match last {
            Component::Normal(s) => tail.push(Some(s.to_os_string())),
            Component::ParentDir => tail.push(None),
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return None,
        }
        if !cur.pop() {
            return None;
        }
    };
    let mut full = existing.clone();
    for seg in tail.into_iter().rev() {
        match seg {
            Some(s) => full.push(s),
            None => {
                full.pop();
            }
        }
    }
    Some((existing, full))
}

#[cfg(windows)]
fn is_windows_unc(raw: &str) -> bool {
    if raw.starts_with(r"\\?\UNC\") || raw.starts_with(r"\\.\UNC\") {
        return true;
    }
    if raw.starts_with(r"\\?\") || raw.starts_with(r"\\.\") {
        return false;
    }
    raw.starts_with(r"\\")
}

#[cfg(windows)]
fn verify_local_filesystem(field: &str, resolved: &Path) -> AppResult<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

    let raw = resolved.to_string_lossy();
    if is_windows_unc(&raw) {
        return Err(AppError::validation_t(
            field,
            "localPathNetworkForbidden",
            &[],
            "本地模式禁止使用网络共享或符号链接指向的网络路径",
        ));
    }
    // 从 \\?\C:\... 或 C:\... 提取盘符根路径 "C:\"
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let mut chars = trimmed.chars();
    let (Some(drive), Some(':')) = (chars.next(), chars.next()) else {
        return Err(AppError::validation_t(
            field,
            "localPathUnverifiable",
            &[],
            "无法确认驱动器类型，请选择本机磁盘目录",
        ));
    };
    let root = format!("{drive}:\\");
    let wide: Vec<u16> = std::ffi::OsStr::new(&root).encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: wide 是以 NUL 结尾的有效 UTF-16 驱动器根路径
    let dtype = unsafe { GetDriveTypeW(wide.as_ptr()) };
    // DRIVE_FIXED = 3, DRIVE_REMOVABLE = 2, DRIVE_RAMDISK = 6; 拒绝 DRIVE_REMOTE(4) / DRIVE_UNKNOWN(0) / DRIVE_NO_ROOT_DIR(1)
    match dtype {
        2 | 3 | 6 => Ok(()),
        4 => Err(AppError::validation_t(
            field,
            "localPathNetworkForbidden",
            &[],
            "本地模式禁止使用映射的网络驱动器（NAS/SMB），请改用远程客户端模式",
        )),
        _ => Err(AppError::validation_t(
            field,
            "localPathUnverifiable",
            &[],
            "无法确认该目录属于本机磁盘，已限制使用",
        )),
    }
}

#[cfg(target_os = "macos")]
fn verify_local_filesystem(field: &str, resolved: &Path) -> AppResult<()> {
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;

    let c_path = CString::new(resolved.as_os_str().as_bytes()).map_err(|_| AppError::validation_t(field, "localPathUnverifiable", &[], "路径包含非法字符"))?;
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: c_path 是有效 NUL 结尾字节串，stat 是有效可写缓冲区
    let rc = unsafe { libc::statfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return Err(AppError::validation_t(
            field,
            "localPathUnverifiable",
            &[],
            "无法确认该路径所属文件系统，已限制使用",
        ));
    }
    // SAFETY: f_fstypename 是定长 NUL 结尾 C 字符串
    let fs_type = unsafe { CStr::from_ptr(stat.f_fstypename.as_ptr()) }.to_string_lossy().to_ascii_lowercase();
    let is_local = (stat.f_flags & (libc::MNT_LOCAL as u32)) != 0;
    let is_network_fs = matches!(
        fs_type.as_str(),
        "smbfs" | "nfs" | "afpfs" | "webdav" | "cifs" | "ftp" | "osxfuse" | "macfuse" | "fuse" | "autofs"
    );
    if !is_local || is_network_fs {
        return Err(AppError::validation_t(
            field,
            "localPathNetworkForbidden",
            &[],
            "本地模式禁止使用 NAS / SMB / NFS 等网络挂载目录，请改用远程客户端模式连接服务端",
        ));
    }
    Ok(())
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn verify_local_filesystem(_field: &str, _resolved: &Path) -> AppResult<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_valid_local_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let data_root = tmp.path().join("data");
        let media = tmp.path().join("media/Anime");
        std::fs::create_dir_all(&media).unwrap();
        validate_local_business_path("storage.libraryDir", &media, &data_root).expect("合法本地目录应通过");
        // 尚不存在的子目录应回溯到已存在的本地父目录并通过
        validate_local_business_path("storage.libraryDir", &media.join("NewSub/Deep"), &data_root).expect("本地子目录应通过");
    }

    #[test]
    fn rejects_relative_and_remote_client_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let data_root = tmp.path().join("data");
        std::fs::create_dir_all(&data_root).unwrap();
        // 即使 <data_root>/remote 尚未创建，也必须被拦截
        let nonexistent_remote = data_root.join("remote/sub");
        assert!(validate_local_business_path("path", &nonexistent_remote, &data_root).is_err());

        let remote_dir = data_root.join("remote/cache");
        std::fs::create_dir_all(&remote_dir).unwrap();

        assert!(validate_local_business_path("path", Path::new("relative/dir"), &data_root).is_err());
        assert!(validate_local_business_path("path", &remote_dir, &data_root).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_pointing_into_remote_client_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let data_root = tmp.path().join("data");
        let remote_dir = data_root.join("remote");
        std::fs::create_dir_all(&remote_dir).unwrap();
        let link = tmp.path().join("sneaky-link");
        std::os::unix::fs::symlink(&remote_dir, &link).unwrap();

        assert!(
            validate_local_business_path("path", &link, &data_root).is_err(),
            "指向远程数据目录的符号链接必须被拒绝"
        );
    }
}
