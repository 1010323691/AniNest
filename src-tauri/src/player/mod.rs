//! 原生播放：以独立窗口运行随应用分发的 mpv，并通过 JSON IPC 控制与回读进度。
//! 桌面版默认用播放页（WebView 里的 `<video>`），只在开了超分 / 插帧、macOS 播 MKV、播放页解码失败时才用这里，
//! 见 docs/dev/adr/0008-unified-player.md；选择独立窗口而非嵌入 WebView 的原因见 docs/dev/adr/0004-player.md。

pub mod enhance;
pub mod ipc;
pub mod session;
pub mod skip;
pub mod tracks;

use std::path::{Path, PathBuf};

pub const BIN_ENV: &str = "ANINEST_MPV_BIN";

/// 查找 mpv：环境变量 → 随应用分发的资源目录 → PATH → macOS 常见安装位置。
pub fn locate(resource_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(BIN_ENV).map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let name = if cfg!(windows) { "mpv.exe" } else { "mpv" };
    if let Some(p) = resource_dir.and_then(bundled).filter(|p| p.is_file()) {
        return Some(p);
    }
    if let Some(p) = std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())) {
        return Some(p);
    }
    // macOS 从访达启动的应用拿不到终端的 PATH：检查 mpv.app 与 Homebrew 的常见位置
    if cfg!(target_os = "macos") {
        let home_app = dirs::home_dir().map(|h| h.join("Applications/mpv.app/Contents/MacOS/mpv"));
        return [
            Some(PathBuf::from("/Applications/mpv.app/Contents/MacOS/mpv")),
            home_app,
            Some(PathBuf::from("/opt/homebrew/bin/mpv")),
            Some(PathBuf::from("/usr/local/bin/mpv")),
        ]
        .into_iter()
        .flatten()
        .find(|p| p.is_file());
    }
    None
}

/// 随应用分发的 mpv：Windows 为 `mpv/mpv.exe`（scripts/fetch-mpv.ps1）；
/// macOS 为 `mpv/mpv.app`（scripts/fetch-mpv-macos.sh，官方构建要求 macOS 15+，更低版本的系统上跳过）
fn bundled(resource_dir: &Path) -> Option<PathBuf> {
    let dir = resource_dir.join("mpv");
    if cfg!(target_os = "macos") {
        if !enhance::macos_at_least(15) {
            return None;
        }
        let app = dir.join("mpv.app");
        #[cfg(target_os = "macos")]
        clear_quarantine(&app);
        Some(app.join("Contents/MacOS/mpv"))
    } else {
        Some(dir.join(if cfg!(windows) { "mpv.exe" } else { "mpv" }))
    }
}

/// 从网上下载的安装包里每个文件都带隔离属性。用户放行的是 AniNest.app，包内的 mpv.app 仍会被 Gatekeeper
/// 单独拦下（报「无法验证」或卡住不启动），所以在用到它之前清掉它的隔离属性；每个进程只做一次，失败时
/// （如应用被系统随机转移到只读位置运行）照常返回路径，由系统提示用户
#[cfg(target_os = "macos")]
fn clear_quarantine(app: &Path) {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        if !app.is_dir() {
            return;
        }
        match std::process::Command::new("/usr/bin/xattr")
            .args(["-dr", "com.apple.quarantine"])
            .arg(app)
            .output()
        {
            Ok(out) if !out.status.success() => {
                tracing::warn!(stderr = %String::from_utf8_lossy(&out.stderr).trim(), "清除随包 mpv 的隔离属性失败")
            }
            Err(e) => tracing::warn!(error = %e, "清除随包 mpv 的隔离属性失败"),
            Ok(_) => {}
        }
    });
}

pub struct LaunchOptions<'a> {
    pub file: &'a Path,
    pub title: &'a str,
    pub start: Option<f64>,
    pub hardware_decoding: bool,
    pub ipc_path: &'a str,
    pub config_dir: &'a Path,
    /// 截图（`s` 键）保存目录；不设时 mpv 存到进程的工作目录（Windows 上可能是没有写权限的 Program Files）
    pub screenshot_dir: Option<&'a Path>,
    /// 追番设置里首选繁体字幕：字幕语言优先级跟着换
    pub prefer_traditional: bool,
    /// 插帧要把硬解的帧拷回内存交给 VapourSynth：硬件解码改用 copy-back 模式
    pub copy_back: bool,
    /// 画质增强（超分着色器、插帧滤镜）的参数，见 [`enhance::prepare`]
    pub extra: &'a [String],
}

const SLANG_HANS: &str = "chs,sc,zh-Hans,zh-CN,zh,chi,cht,tc,zh-Hant";
const SLANG_HANT: &str = "cht,tc,zh-Hant,zh-TW,zh-HK,zh,chi,chs,sc,zh-Hans";

/// 截图默认目录：系统「图片」目录下的 AniNest
pub fn default_screenshot_dir() -> Option<PathBuf> {
    dirs::picture_dir().or_else(dirs::home_dir).map(|d| d.join("AniNest"))
}

/// mpv 启动参数（独立配置目录，不读取用户已有的 mpv 配置）。
pub fn launch_args(o: &LaunchOptions<'_>) -> Vec<String> {
    let mut args = vec![
        format!("--config-dir={}", o.config_dir.display()),
        format!("--input-ipc-server={}", o.ipc_path),
        "--force-window=yes".into(),
        // 播完不自行退出：由应用决定加载下一集或发送 quit，避免自动连播时播放器先退出
        "--idle=yes".into(),
        "--keep-open=no".into(),
        "--save-position-on-quit=no".into(),
        "--osc=yes".into(),
        format!(
            "--hwdec={}",
            match (o.hardware_decoding, o.copy_back) {
                (false, _) => "no",
                (true, false) => "auto-safe",
                (true, true) => "auto-copy-safe",
            }
        ),
        "--sub-auto=fuzzy".into(),
        format!("--slang={}", if o.prefer_traditional { SLANG_HANT } else { SLANG_HANS }),
        "--alang=jpn,ja,jp".into(),
        format!("--force-media-title={}", o.title),
        "--autofit-larger=90%x90%".into(),
    ];
    if let Some(dir) = o.screenshot_dir {
        args.push(format!("--screenshot-directory={}", dir.display()));
        args.push("--screenshot-template=%F-%wH.%wM.%wS".into());
    }
    args.extend(o.extra.iter().cloned());
    if let Some(s) = o.start.filter(|s| *s > 1.0) {
        args.push(format!("--start={s:.1}"));
    }
    args.push("--".into());
    args.push(o.file.to_string_lossy().into_owned());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_args_with_resume_and_separator() {
        let args = launch_args(&LaunchOptions {
            file: Path::new("/lib/番剧/Season 01/Episode 01.mkv"),
            title: "番剧 · 第 1 集",
            start: Some(123.456),
            hardware_decoding: false,
            ipc_path: "/tmp/x.sock",
            config_dir: Path::new("/cfg"),
            screenshot_dir: Some(Path::new("/pics/AniNest")),
            prefer_traditional: true,
            copy_back: false,
            extra: &["--vf=x".to_owned()],
        });
        assert!(args.contains(&"--vf=x".to_owned()), "画质增强参数在文件路径之前");
        assert!(args.contains(&"--start=123.5".to_owned()));
        assert!(args.contains(&"--screenshot-directory=/pics/AniNest".to_owned()));
        assert!(args.iter().any(|a| a.starts_with("--slang=cht,")), "首选繁体时繁体字幕优先");
        assert!(args.contains(&"--hwdec=no".to_owned()));
        assert_eq!(args[args.len() - 2], "--", "文件路径前必须有 -- 防止被解析为参数");
        assert_eq!(args.last().map(String::as_str), Some("/lib/番剧/Season 01/Episode 01.mkv"));
    }
}
