//! 文件整理工具：Windows 安全文件名、长路径、硬链接优先与跨盘安全复制。

use std::io;
use std::path::{Path, PathBuf};

use crate::config::OrganizeMode;
use crate::core::{AppError, AppResult};

pub const VIDEO_EXTS: &[&str] = &["mkv", "mp4", "webm", "avi", "m4v", "mov", "ts", "m2ts", "flv", "wmv"];
pub const SUBTITLE_EXTS: &[&str] = &["ass", "ssa", "srt", "vtt", "sup"];

pub fn ext_of(p: &Path) -> Option<String> {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase())
}

pub fn is_video(p: &Path) -> bool {
    ext_of(p).is_some_and(|e| VIDEO_EXTS.contains(&e.as_str()))
}

pub fn is_subtitle(p: &Path) -> bool {
    ext_of(p).is_some_and(|e| SUBTITLE_EXTS.contains(&e.as_str()))
}

/// 往上找到第一个存在的目录（目录可能还没创建）
fn existing(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|p| p.exists())
}

/// 目录所在磁盘的可用空间（字节）
pub fn free_space(dir: &Path) -> Option<u64> {
    fs4::available_space(existing(dir)?).ok()
}

/// 两个目录是否在同一块磁盘上；判断不了时按同一块算
pub fn same_volume(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let dev = |p: &Path| existing(p).and_then(|p| std::fs::metadata(p).ok()).map(|m| m.dev());
        match (dev(a), dev(b)) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        }
    }
    #[cfg(not(unix))]
    {
        a.components().next() == b.components().next()
    }
}

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7",
    "LPT8", "LPT9",
];

/// 生成在 Windows 上合法的单级文件/目录名。
pub fn sanitize_component(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s = s.trim_end_matches(['.', ' ']).trim().to_owned();
    if s.chars().count() > 120 {
        s = s.chars().take(120).collect::<String>().trim_end_matches(['.', ' ']).to_owned();
    }
    let stem = s.split('.').next().unwrap_or_default().to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        s.insert(0, '_');
    }
    if s.is_empty() { "_".to_owned() } else { s }
}

/// 番剧目录：`<库>/<番剧名 (年份)>`（Jellyfin/Plex 识别的命名）
pub fn show_dir(library: &Path, anime_title: &str, year: Option<i32>) -> PathBuf {
    let name = match year {
        Some(y) => format!("{} ({y})", anime_title.trim()),
        None => anime_title.trim().to_owned(),
    };
    library.join(sanitize_component(&name))
}

/// 正片：`<库>/<番剧名 (年份)>/Season 01/<番剧名> - S01E08.mkv`
pub fn episode_path(library: &Path, anime_title: &str, year: Option<i32>, season: u32, episode: u32, ext: &str) -> PathBuf {
    show_dir(library, anime_title, year)
        .join(format!("Season {season:02}"))
        .join(format!("{} - S{season:02}E{episode:02}.{ext}", sanitize_component(anime_title)))
}

/// 特别篇（剧场版、OVA、SP 等无集数的视频）：`<库>/<番剧名 (年份)>/Specials/<番剧名> - S00E01.mkv`。
/// 已有与 `src` 内容相同的文件时复用其位置（重复整理不会产生新编号），否则取下一个空闲编号。
pub fn special_path(library: &Path, anime_title: &str, year: Option<i32>, ext: &str, src: &Path) -> PathBuf {
    let dir = show_dir(library, anime_title, year).join("Specials");
    let name = sanitize_component(anime_title);
    let mut used = Vec::new();
    if let Ok(entries) = std::fs::read_dir(long_path(&dir)) {
        for e in entries.flatten() {
            let path = e.path();
            let Some(n) = special_index(&path) else { continue };
            if is_video(&path) && same_content(src, &path).unwrap_or(false) {
                return path;
            }
            used.push(n);
        }
    }
    let next = (1..).find(|n| !used.contains(n)).unwrap_or(1);
    dir.join(format!("{name} - S00E{next:02}.{ext}"))
}

fn special_index(path: &Path) -> Option<u32> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let pos = stem.rfind(" - S00E")?;
    stem[pos + 7..].parse().ok()
}

/// 外挂字幕与视频同名并带语言后缀：`<番剧名> - S01E08.zh-Hans.ass`
pub fn subtitle_path(video: &Path, lang: Option<&str>, ext: &str) -> PathBuf {
    let stem = video.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    match lang {
        Some(l) => video.with_file_name(format!("{stem}.{l}.{ext}")),
        None => video.with_file_name(format!("{stem}.{ext}")),
    }
}

/// 从字幕文件名识别语言（`xxx.sc.ass`、`[CHT].srt`、`.jpsc.ass` 等），返回 BCP 47 标签
pub fn subtitle_lang(file_name: &str) -> Option<&'static str> {
    let lower = file_name.to_lowercase();
    let tokens: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '-').filter(|t| !t.is_empty()).collect();
    let has = |words: &[&str]| tokens.iter().any(|t| words.contains(t)) || words.iter().any(|w| !w.is_ascii() && lower.contains(w));
    let hans = has(&["sc", "chs", "gb", "jpsc", "scjp", "zh-hans", "zh-cn", "简", "简体", "简中", "简日"]);
    let hant = has(&[
        "tc", "cht", "big5", "jptc", "tcjp", "zh-hant", "zh-tw", "zh-hk", "繁", "繁体", "繁體", "繁中", "繁日",
    ]);
    match (hans, hant) {
        (true, false) => Some("zh-Hans"),
        (false, true) => Some("zh-Hant"),
        (true, true) => Some("zh"),
        _ if has(&["ja", "jp", "jpn", "日"]) => Some("ja"),
        _ if has(&["en", "eng"]) => Some("en"),
        _ => None,
    }
}

/// 同一集的其他旧文件：与 `video` 同名但扩展名不同的视频，以及按 [`subtitle_path`] 规则命名的外挂字幕。
/// 换版本时先把它们移入回收站，保证每集只留一份视频和与之匹配的字幕。
/// 只认完全同名的文件：用户自己放的 `xxx - S01E01.commentary.mkv` 之类不算旧版本。
pub fn stale_siblings(video: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (video.parent(), video.file_stem()) else {
        return Vec::new();
    };
    let stem = stem.to_string_lossy().into_owned();
    let is_stale = |p: &Path| -> bool {
        if !std::fs::symlink_metadata(long_path(p)).is_ok_and(|m| m.is_file()) {
            return false;
        }
        let Some(file_stem) = p.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
            return false;
        };
        if is_video(p) {
            return file_stem == stem;
        }
        if !is_subtitle(p) {
            return false;
        }
        // 字幕：`<名>.ass`、`<名>.<语言>.ass`、`<名>.<语言>2.ass`
        match file_stem.strip_prefix(&stem) {
            Some("") => true,
            Some(rest) => rest.strip_prefix('.').is_some_and(|tag| {
                let tag = tag.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches('.');
                tag.is_empty() || SUBTITLE_TAGS.contains(&tag)
            }),
            None => false,
        }
    };
    std::fs::read_dir(long_path(dir))
        .map(|rd| rd.flatten().map(|e| dir.join(e.file_name())).filter(|p| p != video && is_stale(p)).collect())
        .unwrap_or_default()
}

/// [`subtitle_lang`] 可能给出的语言标签
const SUBTITLE_TAGS: &[&str] = &["zh-Hans", "zh-Hant", "zh", "ja", "en"];

/// 当文件大小相同、且不是同一硬链接时，逐块比较完整内容。
pub fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    use std::io::Read;
    let (ma, mb) = (std::fs::metadata(long_path(a))?, std::fs::metadata(long_path(b))?);
    if ma.len() != mb.len() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if ma.dev() == mb.dev() && ma.ino() == mb.ino() {
            return Ok(true);
        }
    }
    const CHUNK: usize = 64 * 1024;
    let (mut fa, mut fb) = (std::fs::File::open(long_path(a))?, std::fs::File::open(long_path(b))?);
    let (mut ba, mut bb) = (vec![0; CHUNK], vec![0; CHUNK]);
    let mut remaining = ma.len();
    while remaining > 0 {
        let n = remaining.min(CHUNK as u64) as usize;
        fa.read_exact(&mut ba[..n])?;
        fb.read_exact(&mut bb[..n])?;
        if ba[..n] != bb[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok(true)
}

/// 解析符号链接后，`path`（或它最近的已存在上级目录）是否仍在媒体库根目录内。
/// 库里有指向外部目录的链接时，整理、替换、改名都不能借道链接改到库外的文件。
pub fn inside_library(library: &Path, path: &Path) -> bool {
    match (real_path(library), real_path(path)) {
        (Some(root), Some(real)) => real.starts_with(root),
        _ => false,
    }
}

/// 解析最近的已存在上级目录中的符号链接，再接上尚不存在的部分
fn real_path(path: &Path) -> Option<PathBuf> {
    let mut existing = path.to_path_buf();
    let mut tail = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(long_path(&existing)) {
            let mut out = real;
            for c in tail.iter().rev() {
                out.push(c);
            }
            return Some(out);
        }
        tail.push(existing.file_name()?.to_os_string());
        if !existing.pop() {
            return None;
        }
    }
}

/// Windows 下为超长绝对路径加上 `\\?\` 前缀。
pub fn long_path(p: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = p.as_os_str().to_string_lossy();
        if p.is_absolute() && s.len() >= 240 && !s.starts_with(r"\\?\") {
            return if let Some(unc) = s.strip_prefix(r"\\") {
                PathBuf::from(format!(r"\\?\UNC\{unc}"))
            } else {
                PathBuf::from(format!(r"\\?\{s}"))
            };
        }
    }
    p.to_path_buf()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    HardLinked,
    Copied,
    /// 替换了内容不同的旧版本（旧文件已移入回收站）
    Replaced,
    AlreadyExists,
}

/// 将源文件放入媒体库，不移动、不修改源文件（保证做种不受影响）。
/// - 目标已存在且内容相同：视为已整理
/// - 目标已存在但内容不同（新版本）：新文件就位后再把旧文件移入回收站，任何时刻都至少有一个版本可用
/// - 新文件总是先放到临时文件（硬链接或复制并校验大小），再改名到目标位置
///
/// 被替换的旧文件经 [`discard`] 处理，`library` 为媒体库根目录。
pub fn place(src: &Path, dst: &Path, mode: OrganizeMode, library: &Path) -> AppResult<Placed> {
    let (src, dst) = (long_path(src), long_path(dst));
    let src_meta = std::fs::metadata(&src)?;
    let existing = std::fs::metadata(&dst).ok();
    if existing.is_some() && same_content(&src, &dst)? {
        return Ok(Placed::AlreadyExists);
    }
    let parent = dst.parent().ok_or_else(|| AppError::Platform("无效的目标路径".into()))?;
    if !inside_library(library, parent) {
        return Err(AppError::Conflict(format!("目标位置经符号链接指向媒体库之外，已拒绝：{}", dst.display())));
    }
    std::fs::create_dir_all(parent)?;
    if std::fs::symlink_metadata(&dst).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(AppError::Conflict(format!("目标是符号链接，已拒绝替换：{}", dst.display())));
    }

    let ext = ext_of(&dst).unwrap_or_default();
    let tmp = dst.with_extension(format!("{ext}.aninest-part"));
    let _ = std::fs::remove_file(&tmp);
    let mut linked = false;
    if mode == OrganizeMode::HardlinkFirst {
        check_space(parent, 0)?;
        match std::fs::hard_link(&src, &tmp) {
            Ok(()) => linked = true,
            Err(e) => tracing::debug!(error = %e, "硬链接失败，改为复制"),
        }
    }
    if !linked {
        // 复制需要完整的文件大小
        check_space(parent, src_meta.len())?;
        let copied = (|| -> io::Result<()> {
            std::fs::copy(&src, &tmp)?;
            if std::fs::metadata(&tmp)?.len() != src_meta.len() {
                return Err(io::Error::other("复制后的文件大小不一致"));
            }
            Ok(())
        })();
        if let Err(e) = copied {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
    }

    if existing.is_none() {
        if let Err(e) = std::fs::rename(&tmp, &dst) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        return Ok(if linked { Placed::HardLinked } else { Placed::Copied });
    }

    // 替换：先给旧文件建一个硬链接备份，再用改名原子覆盖（任何时刻正式路径上都有文件），
    // 最后把备份移入回收站。文件系统不支持硬链接时退回「先改名备份再就位」，中断由启动时的恢复补救
    let backup = dst.with_extension(format!("{ext}.aninest-old"));
    let _ = std::fs::remove_file(&backup);
    if std::fs::hard_link(&dst, &backup).is_ok() {
        if let Err(e) = std::fs::rename(&tmp, &dst) {
            let _ = std::fs::remove_file(&backup);
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        if let Err(e) = discard_backup(&backup, library) {
            tracing::warn!(file = %backup.display(), error = %e, "旧版本未能移走，已保留在原目录，下次启动时重试");
        }
        return Ok(Placed::Replaced);
    }
    if let Err(e) = std::fs::rename(&dst, &backup) {
        let _ = std::fs::remove_file(&tmp);
        return Err(AppError::Conflict(format!("无法替换已有文件：{}（{e}）", dst.display())));
    }
    if let Err(e) = std::fs::rename(&tmp, &dst) {
        let _ = std::fs::rename(&backup, &dst);
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    if let Err(e) = discard_backup(&backup, library) {
        tracing::warn!(file = %backup.display(), error = %e, "旧版本未能移走，已保留在原目录，下次启动时重试");
    }
    Ok(Placed::Replaced)
}

/// 媒体库内无回收站可用时（SMB、NAS 等网络盘）的替代位置
pub const FALLBACK_TRASH: &str = ".aninest-trash";

/// 回收目录里的文件保留的天数，过期由 [`purge_fallback_trash`] 清除
pub const FALLBACK_TRASH_DAYS: i64 = 30;
const TRASH_STAMP: &str = "%Y%m%d-%H%M%S";
const TRASH_COPY_PREFIX: &str = "-copy-";
const TRASH_BATCH_SUFFIX_LEN: usize = 12;
const TRASH_PENDING_PREFIX: &str = ".aninest-trash-pending-";

/// 丢弃媒体库中的旧文件：桌面版优先移入系统回收站；网络盘等没有回收站时，移到媒体库根目录下的
/// `.aninest-trash/<时间>/`，用户可自行恢复，[`FALLBACK_TRASH_DAYS`] 天后自动清除。
/// 服务端版（Docker、NAS）不用系统回收站：容器里会移进挂载点下没人清空的 `.Trash-<uid>`，空间永不释放。
/// 测试中直接删除，避免污染系统回收站。
pub fn discard(path: &Path, library: &Path) -> io::Result<()> {
    discard_impl(path, library, DiscardMode::Existing)
}

/// 用于已登记的媒体：原路径确实没有文件时可继续移除登记，有待回收副本时先完成回收。
pub fn discard_registered(path: &Path, library: &Path, was_pending: bool) -> io::Result<()> {
    let mode = if was_pending { DiscardMode::Resume } else { DiscardMode::IfPresent };
    discard_impl(path, library, mode)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiscardMode {
    Existing,
    IfPresent,
    Resume,
}

/// 检查源卷上与原路径对应的暂存，既用于重试，也用于更新媒体库状态。
pub(super) fn staged_trash_file(path: &Path) -> io::Result<Option<PathBuf>> {
    let pending = pending_trash_source(&long_path(path))?;
    match std::fs::symlink_metadata(pending.parent().expect("staging path has a directory")) {
        Ok(dir) if dir.is_dir() => match std::fs::symlink_metadata(&pending) {
            Ok(m) if m.is_file() => Ok(Some(pending)),
            Ok(_) => Err(io::Error::other("回收暂存路径不是普通文件")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        },
        Ok(_) => Err(io::Error::other("回收暂存路径不是普通目录")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn discard_impl(path: &Path, library: &Path, mode: DiscardMode) -> io::Result<()> {
    let source = long_path(path);
    let staged = staged_trash_file(&source)?;
    if staged.is_none() {
        if mode == DiscardMode::Resume {
            return Err(io::Error::new(io::ErrorKind::NotFound, "暂时找不到待回收文件，请检查源磁盘后重试"));
        }
        if cfg!(test) {
            return match std::fs::remove_file(&source) {
                Err(e) if mode == DiscardMode::IfPresent && e.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            };
        }
        match std::fs::symlink_metadata(&source) {
            Err(e) if mode == DiscardMode::IfPresent && e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    let trashed = if staged.is_some() {
        Err("续做上一次未完成的跨卷回收".to_owned())
    } else {
        #[cfg(all(feature = "desktop", not(target_os = "android")))]
        {
            trash::delete(path).map_err(|e| e.to_string())
        }
        #[cfg(any(not(feature = "desktop"), target_os = "android"))]
        {
            Err("当前平台不使用系统回收站".to_owned())
        }
    };
    match trashed {
        Ok(()) => Ok(()),
        Err(e) => {
            tracing::debug!(error = %e, "回收站不可用，移到媒体库内的回收目录");
            let (target, durable_parent) = fallback_trash_target(path, library)?;
            if let Some(pending) = staged {
                let dir = pending.parent().expect("staging path has a directory");
                finish_trash_copy(&source, &target, recoverable_trash_path(&pending)?, dir, &durable_parent)?;
                return check_replaced_trash_source(&source);
            }
            match std::fs::rename(&source, &target) {
                Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
                    copy_into_trash(&source, &target, &durable_parent)?;
                    check_replaced_trash_source(&source)
                }
                result => result,
            }
        }
    }
}

/// 在媒体库回收目录里为 `path` 选一个空闲的目标名，返回目标路径和需要同步到的最上层已存在目录。
fn fallback_trash_target(path: &Path, library: &Path) -> io::Result<(PathBuf, PathBuf)> {
    let library = std::path::absolute(library)?;
    let dir = long_path(&library.join(FALLBACK_TRASH).join(chrono::Local::now().format(TRASH_STAMP).to_string()));
    let durable_parent = dir
        .ancestors()
        .skip(2)
        .find(|path| path.is_dir())
        .ok_or_else(|| io::Error::other("没有可用的回收目录上级路径"))?
        .to_path_buf();
    std::fs::create_dir_all(&dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let name = name.trim_end_matches(".aninest-old").to_owned();
    let mut target = dir.join(&name);
    let mut n = 2;
    while target.exists() {
        target = dir.join(format!("{n}-{name}"));
        n += 1;
    }
    Ok((long_path(&target), durable_parent))
}

/// 丢弃换版留下的旧版本（`*.aninest-old`）。这个文件只由 AniNest 自己创建和使用，
/// 所以不经源卷上的隐藏暂存：跨卷时直接复制到回收目录，确认持久化后再删除备份。
/// 任何一步失败，备份都原样留在原目录，由启动时的 [`super::service::Library::recover_replacements`] 重试。
pub fn discard_backup(backup: &Path, library: &Path) -> io::Result<()> {
    let source = long_path(backup);
    if cfg!(test) {
        return std::fs::remove_file(&source);
    }
    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    match trash::delete(&source) {
        Ok(()) => return Ok(()),
        Err(e) => tracing::debug!(error = %e, "回收站不可用，移到媒体库内的回收目录"),
    }
    move_backup_to_fallback_trash(&source, library)
}

fn move_backup_to_fallback_trash(backup: &Path, library: &Path) -> io::Result<()> {
    let (target, durable_parent) = fallback_trash_target(backup, library)?;
    match std::fs::rename(backup, &target) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => copy_backup_into_trash(backup, &target, &durable_parent),
        result => result,
    }
}

fn copy_backup_into_trash(backup: &Path, target: &Path, durable_parent: &Path) -> io::Result<()> {
    publish_trash_copy(backup, target, durable_parent)?;
    std::fs::remove_file(backup)
}

fn copy_into_trash(source: &Path, target: &Path, durable_parent: &Path) -> io::Result<()> {
    let (staged, dir) = stage_trash_source(source)?;
    finish_trash_copy(source, target, staged, &dir, durable_parent)
}

fn pending_trash_source(source: &Path) -> io::Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let source_dir = source.parent().ok_or_else(|| io::Error::other("无效的源目录"))?;
    let name = source.file_name().ok_or_else(|| io::Error::other("无效的源文件名"))?;
    let key: String = Sha256::digest(name.as_encoded_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(long_path(&source_dir.join(format!("{TRASH_PENDING_PREFIX}{key}")).join(name)))
}

fn recoverable_trash_path(path: &Path) -> io::Result<tempfile::TempPath> {
    let mut recoverable = tempfile::TempPath::try_from_path(path)?;
    recoverable.disable_cleanup(true);
    Ok(recoverable)
}

fn check_replaced_trash_source(source: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(source) {
        Ok(_) => Err(io::Error::new(io::ErrorKind::AlreadyExists, "原文件已回收，原路径出现了新文件并已保留")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn stage_trash_source(source: &Path) -> io::Result<(tempfile::TempPath, PathBuf)> {
    if !std::fs::symlink_metadata(source)?.is_file() {
        return Err(io::Error::other("只能将普通文件复制到回收目录"));
    }
    let staged = pending_trash_source(source)?;
    let dir = staged.parent().expect("staging path has a directory").to_path_buf();
    // Windows 沿用父目录 ACL；Unix 上的媒体暂存在应用专用目录。
    #[cfg(unix)]
    let created = {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(&dir)
    };
    #[cfg(not(unix))]
    let created = std::fs::create_dir(&dir);
    match created {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && std::fs::symlink_metadata(&dir)?.is_dir() => {}
        Err(e) => return Err(e),
    }
    match std::fs::symlink_metadata(&staged) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "回收暂存已经存在")),
    }
    #[cfg(unix)]
    std::fs::File::open(dir.parent().expect("staging directory has a parent"))?.sync_all()?;
    let recoverable = recoverable_trash_path(&staged)?;
    std::fs::rename(source, &staged)?;
    // 源路径与暂存路径固定对应，重启后也可续做。
    Ok((recoverable, dir))
}

fn finish_trash_copy(source: &Path, target: &Path, staged: tempfile::TempPath, dir: &Path, durable_parent: &Path) -> io::Result<()> {
    let result = publish_trash_copy(&staged, target, durable_parent);
    if let Err(error) = result {
        if let Err(restore) = staged.persist_noclobber(source) {
            return Err(io::Error::other(format!(
                "回收失败（{error}），无法恢复到原路径（{}）；文件保存在 {}",
                restore.error,
                restore.path.display()
            )));
        }
        let _ = std::fs::remove_dir(dir);
        return Err(error);
    }
    std::fs::remove_file(&staged).map_err(|e| io::Error::other(format!("回收副本已保存，暂存文件 {} 清理失败：{e}", staged.display())))?;
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

fn publish_trash_copy(staged: &Path, target: &Path, durable_parent: &Path) -> io::Result<()> {
    let dir = target.parent().ok_or_else(|| io::Error::other("无效的回收目录"))?;
    if !std::fs::symlink_metadata(staged)?.is_file() {
        return Err(io::Error::other("只能将普通文件复制到回收目录"));
    }
    let mut input = std::fs::File::open(staged)?;
    let metadata = input.metadata()?;
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    let size = io::copy(&mut input, temporary.as_file_mut())?;
    if size != metadata.len() || input.metadata()?.modified()? != metadata.modified()? {
        return Err(io::Error::other("复制期间源文件已改动"));
    }
    temporary.as_file().sync_all()?;
    commit_trash_copy(temporary, target, dir, durable_parent)
}

#[cfg(unix)]
fn commit_trash_copy(temporary: tempfile::NamedTempFile, target: &Path, dir: &Path, durable_parent: &Path) -> io::Result<()> {
    match temporary.persist_noclobber(target) {
        Ok(file) => sync_trash_copy(&file, dir, durable_parent),
        Err(e) if no_clobber_unsupported(&e.error) => {
            // exFAT 等卷不支持用于独占发布的硬链接或重命名标志。独占批次目录保证目标名为空。
            let trash = dir.parent().ok_or(e.error)?;
            let name = target.file_name().ok_or_else(|| io::Error::other("无效的回收文件名"))?;
            let stamp = chrono::Local::now().format(TRASH_STAMP);
            let batch = tempfile::Builder::new()
                .prefix(&format!("{stamp}{TRASH_COPY_PREFIX}"))
                .rand_bytes(TRASH_BATCH_SUFFIX_LEN)
                .tempdir_in(trash)?;
            std::fs::rename(e.file.path(), batch.path().join(name))?;
            sync_trash_copy(e.file.as_file(), batch.path(), durable_parent)?;
            let _ = batch.keep();
            Ok(())
        }
        Err(e) => Err(e.error),
    }
}

#[cfg(unix)]
fn no_clobber_unsupported(error: &io::Error) -> bool {
    #[cfg(target_os = "macos")]
    if error.raw_os_error() == Some(libc::ENOTSUP) {
        return true;
    }
    error.kind() == io::ErrorKind::Unsupported
}

#[cfg(unix)]
fn sync_trash_copy(file: &std::fs::File, dir: &Path, durable_parent: &Path) -> io::Result<()> {
    // 从批次目录向上写入目录项，确认目的位置持久化后才能删除源卷暂存。
    for parent in dir.ancestors() {
        std::fs::File::open(parent)?.sync_all()?;
        if parent == durable_parent {
            break;
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: file still owns the open descriptor and F_FULLFSYNC takes no extra argument.
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) } == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = file;
    Ok(())
}

#[cfg(windows)]
fn commit_trash_copy(temporary: tempfile::NamedTempFile, target: &Path, _dir: &Path, _durable_parent: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};

    let temporary = temporary.into_temp_path();
    let from: Vec<_> = temporary.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<_> = target.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: both paths are live, NUL-terminated UTF-16 buffers. Existing targets are kept.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// 清除回收目录里超过 `max_days` 天的批次（按目录名里的时间），返回清除的批次数
pub fn purge_fallback_trash(library: &Path, max_days: i64) -> usize {
    purge_trash_before(library, chrono::Local::now().naive_local() - chrono::Duration::days(max_days))
}

fn purge_trash_before(library: &Path, cutoff: chrono::NaiveDateTime) -> usize {
    let Ok(entries) = std::fs::read_dir(long_path(&library.join(FALLBACK_TRASH))) else {
        return 0;
    };
    let mut purged = 0;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let (stamp, suffix) = name.split_at_checked(15).unwrap_or(("", ""));
        let recognized_suffix = suffix.is_empty()
            || suffix
                .strip_prefix(TRASH_COPY_PREFIX)
                .is_some_and(|s| s.len() == TRASH_BATCH_SUFFIX_LEN && s.bytes().all(|b| b.is_ascii_alphanumeric()));
        let Ok(at) = chrono::NaiveDateTime::parse_from_str(stamp, TRASH_STAMP) else {
            continue;
        };
        if recognized_suffix && at < cutoff && e.path().is_dir() {
            match std::fs::remove_dir_all(e.path()) {
                Ok(()) => purged += 1,
                Err(err) => tracing::warn!(dir = %e.path().display(), error = %err, "清除过期的回收目录失败"),
            }
        }
    }
    purged
}

/// 检查剩余空间：需要 `size` 字节外加 64MB 余量（硬链接时 `size` 为 0）。
fn check_space(dir: &Path, size: u64) -> AppResult<()> {
    let need = size + (64 << 20);
    match fs4::available_space(dir) {
        Ok(free) if free < need => Err(AppError::Platform(format!("磁盘空间不足：需要 {} MB，剩余 {} MB", need >> 20, free >> 20))),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purges_only_expired_trash_batches() {
        let tmp = tempfile::tempdir().expect("tmp");
        let trash = tmp.path().join(FALLBACK_TRASH);
        for d in [
            "20260101-000000",
            "20260101-000000-copy-aAbBcC001122",
            "20261201-120000",
            "20260101-000000-personal",
        ] {
            std::fs::create_dir_all(trash.join(d)).expect("mkdir");
            std::fs::write(trash.join(d).join("a.mkv"), b"x").expect("write");
        }
        let cutoff = chrono::NaiveDateTime::parse_from_str("20261101-000000", TRASH_STAMP).expect("cutoff");
        assert_eq!(purge_trash_before(tmp.path(), cutoff), 2);
        assert!(!trash.join("20260101-000000").exists());
        assert!(!trash.join("20260101-000000-copy-aAbBcC001122").exists());
        assert!(trash.join("20261201-120000").exists());
        assert!(trash.join("20260101-000000-personal").exists(), "用户自己放进去的目录不动");
    }

    #[test]
    fn equal_length_versions_are_compared_beyond_the_sampled_ranges() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("download.mkv");
        let dst = tmp.path().join("library.mkv");
        let original = vec![0; 1024 * 1024];
        let mut corrected = original.clone();
        corrected[256 * 1024] = 1;
        std::fs::write(&src, &corrected).unwrap();
        std::fs::write(&dst, &original).unwrap();
        assert_eq!(place(&src, &dst, OrganizeMode::Copy, tmp.path()).unwrap(), Placed::Replaced);
        assert_eq!(std::fs::read(dst).unwrap(), corrected);
    }

    #[test]
    fn copied_trash_entry_commits_before_removing_original() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source.mkv");
        let target = tmp.path().join("trash.mkv");
        std::fs::write(&source, b"source").unwrap();
        std::fs::write(&target, b"existing").unwrap();
        assert!(copy_into_trash(&source, &target, tmp.path()).is_err());
        assert_eq!(std::fs::read(&source).unwrap(), b"source");
        assert_eq!(std::fs::read(&target).unwrap(), b"existing");
        std::fs::remove_file(&target).unwrap();
        copy_into_trash(&source, &target, tmp.path()).unwrap();
        assert!(!source.exists());
        assert_eq!(std::fs::read(target).unwrap(), b"source");
    }

    #[test]
    fn failed_backup_copy_keeps_the_backup_in_place_for_a_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let backup = tmp.path().join("ep.mkv.aninest-old");
        let target = tmp.path().join("trash.mkv");
        std::fs::write(&backup, b"old").unwrap();
        std::fs::write(&target, b"occupied").unwrap();
        assert!(copy_backup_into_trash(&backup, &target, tmp.path()).is_err());
        assert_eq!(std::fs::read(&backup).unwrap(), b"old", "失败后备份留在原目录");
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 2, "不留下隐藏暂存");
        std::fs::remove_file(&target).unwrap();
        copy_backup_into_trash(&backup, &target, tmp.path()).unwrap();
        assert!(!backup.exists());
        assert_eq!(std::fs::read(target).unwrap(), b"old");
    }

    #[test]
    fn copied_trash_entry_preserves_a_file_recreated_at_the_source() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("source.mkv");
        let target = tmp.path().join("trash.mkv");
        std::fs::write(&source, b"before").unwrap();
        let (staged, dir) = stage_trash_source(&source).unwrap();
        std::fs::write(&source, b"replacement").unwrap();
        finish_trash_copy(&source, &target, staged, &dir, tmp.path()).unwrap();
        assert_eq!(std::fs::read(&source).unwrap(), b"replacement");
        assert_eq!(std::fs::read(&target).unwrap(), b"before");

        let (staged, dir) = stage_trash_source(&source).unwrap();
        let retained = staged.to_path_buf();
        std::fs::write(&source, b"second replacement").unwrap();
        assert!(finish_trash_copy(&source, &target, staged, &dir, tmp.path()).is_err());
        assert_eq!(std::fs::read(source).unwrap(), b"second replacement");
        assert_eq!(std::fs::read(target).unwrap(), b"before");
        assert_eq!(std::fs::read(retained).unwrap(), b"replacement");
    }

    #[test]
    fn sanitizes_windows_names() {
        assert_eq!(sanitize_component("Re:Zero  / 第三季?"), "Re Zero 第三季");
        assert_eq!(sanitize_component("CON"), "_CON");
        assert_eq!(sanitize_component("aux.txt"), "_aux.txt");
        assert_eq!(sanitize_component("trailing dots..."), "trailing dots");
        assert_eq!(sanitize_component("::"), "_");
        assert_eq!(sanitize_component(&"长".repeat(200)).chars().count(), 120);
    }

    #[test]
    fn builds_standard_names() {
        let p = episode_path(Path::new("/lib"), "学生会也有洞！", Some(2026), 1, 8, "mkv");
        assert_eq!(p, Path::new("/lib/学生会也有洞！ (2026)/Season 01/学生会也有洞！ - S01E08.mkv"));
        // 非法字符清洗
        let p = episode_path(Path::new("/lib"), "Re:Zero 第三季", None, 1, 12, "mp4");
        assert_eq!(p, Path::new("/lib/Re Zero 第三季/Season 01/Re Zero 第三季 - S01E12.mp4"));
        assert_eq!(
            subtitle_path(&p, Some("zh-Hans"), "ass"),
            Path::new("/lib/Re Zero 第三季/Season 01/Re Zero 第三季 - S01E12.zh-Hans.ass")
        );
    }

    #[test]
    fn detects_subtitle_language() {
        assert_eq!(subtitle_lang("[LoliHouse] X - 01.sc.ass"), Some("zh-Hans"));
        assert_eq!(subtitle_lang("X - 01.CHT.ass"), Some("zh-Hant"));
        assert_eq!(subtitle_lang("X 01 [简体].srt"), Some("zh-Hans"));
        assert_eq!(subtitle_lang("X 01.jptc.ass"), Some("zh-Hant"));
        assert_eq!(subtitle_lang("X 01.ass"), None);
    }

    #[test]
    fn specials_get_stable_numbers() {
        let tmp = tempfile::tempdir().expect("tmp");
        let lib = tmp.path();
        let (a, b, c) = (lib.join("a.mkv"), lib.join("b.mkv"), lib.join("c.mkv"));
        std::fs::write(&a, b"12345").expect("w");
        std::fs::write(&b, b"54321").expect("w");
        std::fs::write(&c, b"123456789").expect("w");
        let first = special_path(lib, "某番", Some(2025), "mkv", &a);
        assert!(first.ends_with("某番 (2025)/Specials/某番 - S00E01.mkv"));
        std::fs::create_dir_all(first.parent().expect("p")).expect("mkdir");
        std::fs::copy(&a, &first).expect("w");
        assert_eq!(special_path(lib, "某番", Some(2025), "mkv", &a), first, "同一个文件复用编号");
        assert!(
            special_path(lib, "某番", Some(2025), "mkv", &b).ends_with("某番 - S00E02.mkv"),
            "大小相同但内容不同"
        );
        assert!(special_path(lib, "某番", Some(2025), "mkv", &c).ends_with("某番 - S00E02.mkv"));
    }

    #[test]
    fn hardlinks_then_detects_existing() {
        let tmp = tempfile::tempdir().expect("tmp");
        let src = tmp.path().join("dl").join("[A] X - 01.mkv");
        std::fs::create_dir_all(src.parent().expect("parent")).expect("mkdir");
        std::fs::write(&src, b"video-bytes").expect("write");
        let dst = episode_path(&tmp.path().join("lib"), "番剧 X", None, 1, 1, "mkv");

        assert_eq!(place(&src, &dst, OrganizeMode::HardlinkFirst, tmp.path()).expect("place"), Placed::HardLinked);
        assert_eq!(std::fs::read(&dst).expect("read"), b"video-bytes");
        assert!(src.exists(), "源文件必须保留以便做种");
        assert_eq!(
            place(&src, &dst, OrganizeMode::HardlinkFirst, tmp.path()).expect("again"),
            Placed::AlreadyExists
        );
    }

    #[test]
    fn copy_mode_and_replaces_new_version() {
        let tmp = tempfile::tempdir().expect("tmp");
        let src = tmp.path().join("a.mkv");
        std::fs::write(&src, b"12345").expect("write");
        let dst = tmp.path().join("lib/b.mkv");
        assert_eq!(place(&src, &dst, OrganizeMode::Copy, tmp.path()).expect("copy"), Placed::Copied);
        assert!(!tmp.path().join("lib/b.mkv.aninest-part").exists());

        // 新版本替换旧文件
        let v2 = tmp.path().join("a-v2.mkv");
        std::fs::write(&v2, b"different-size").expect("write");
        assert_eq!(place(&v2, &dst, OrganizeMode::Copy, tmp.path()).expect("replace"), Placed::Replaced);
        assert_eq!(std::fs::read(&dst).expect("read"), b"different-size");
        assert_eq!(std::fs::read(&src).expect("src"), b"12345", "源文件不受影响");

        // 等长但内容不同的修正版也要替换
        let v3 = tmp.path().join("a-v3.mkv");
        std::fs::write(&v3, b"different-SIZE").expect("write");
        assert_eq!(place(&v3, &dst, OrganizeMode::Copy, tmp.path()).expect("same size"), Placed::Replaced);
        assert_eq!(std::fs::read(&dst).expect("read"), b"different-SIZE");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_write_through_symlinks_out_of_library() {
        let tmp = tempfile::tempdir().expect("tmp");
        let lib = tmp.path().join("lib");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(lib.join("番剧")).expect("mkdir");
        std::fs::create_dir_all(&outside).expect("mkdir");
        std::os::unix::fs::symlink(&outside, lib.join("番剧/Season 01")).expect("link");
        std::fs::write(outside.join("番剧 - S01E01.mkv"), b"keep").expect("w");
        let src = tmp.path().join("new.mkv");
        std::fs::write(&src, b"replacement").expect("w");
        assert!(place(&src, &lib.join("番剧/Season 01/番剧 - S01E01.mkv"), OrganizeMode::Copy, &lib).is_err());
        assert_eq!(std::fs::read(outside.join("番剧 - S01E01.mkv")).expect("r"), b"keep");
        assert!(inside_library(&lib, &lib.join("新番/Season 01/x.mkv")), "尚不存在的库内路径");
    }

    #[test]
    fn stale_siblings_only_match_exact_names() {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = tmp.path();
        let video = dir.join("番剧 - S01E01.mkv");
        for n in [
            "番剧 - S01E01.mkv",
            "番剧 - S01E01.mp4",
            "番剧 - S01E01.zh-Hans.ass",
            "番剧 - S01E01.zh-Hans.2.ass",
            "番剧 - S01E01.ass",
            "番剧 - S01E01.commentary.mkv",
            "番剧 - S01E01.note.ass",
            "番剧 - S01E010.mkv",
        ] {
            std::fs::write(dir.join(n), b"x").expect("w");
        }
        let mut names: Vec<String> = stale_siblings(&video)
            .iter()
            .map(|p| p.file_name().expect("n").to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "番剧 - S01E01.ass",
                "番剧 - S01E01.mp4",
                "番剧 - S01E01.zh-Hans.2.ass",
                "番剧 - S01E01.zh-Hans.ass"
            ]
        );
    }
}
