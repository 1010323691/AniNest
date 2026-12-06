//! 画质增强：超分（AMD FSR 1 着色器，随应用分发）与 2× 插帧（VapourSynth + RIFE）。
//!
//! 插帧要一套运行环境，不进安装包：用户在设置页开启时从 GitHub Releases 下载打好的 zip，校验 SHA-256 后解压到数据目录。
//! - Windows：Python embeddable + VapourSynth R82 + RIFE ncnn Vulkan 插件与模型（`scripts/build-vfi-runtime.ps1`），
//!   约 44 MiB，由随包 mpv 加载。
//! - macOS（Apple 芯片，macOS 15+）：官方 mpv（带 VapourSynth 支持）+ 可移植 CPython + VapourSynth R82 + rifeml 插件
//!   （CoreML 运行 RIFE v4.6，`scripts/build-vfi-runtime-macos.sh`），约 174 MiB。用户自装的 mpv.app 一般不带
//!   VapourSynth，所以开插帧时改用组件里的 mpv。
//!
//! 插帧脚本与着色器随应用发布，每次启动播放器时写到播放器配置目录，两端共用同一个脚本。
//! 路线选型与 Mac 端实测见 docs/dev/design/video-interpolation.md；Windows 方案对比见 PR #48 的说明。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

use crate::config::PlayerSettings;
use crate::core::AppResult;
#[cfg(any(windows, target_os = "macos"))]
use crate::core::host::Host;

pub const EVENT_ENHANCE_CHANGED: &str = "enhance-changed";

/// 插帧运行环境：版本、下载地址、SHA-256、字节数与解压后大小。换版本时与打包脚本的版本号、发布标签一起改
#[cfg(not(target_os = "macos"))]
mod package {
    pub const RUNTIME_VERSION: &str = "r1";
    pub const RUNTIME_URL: &str = "https://github.com/1010323691/AniNest/releases/download/vfi-runtime-r1/aninest-vfi-runtime-r1-win64.zip";
    pub const RUNTIME_SHA256: &str = "d1b601ccf53105d3831b60fda2aac9a74ce405e5588d2152abb52dcc7ac9e083";
    pub const RUNTIME_SIZE: u64 = 25_576_274;
    pub const RUNTIME_DISK: u64 = 44 * 1024 * 1024;
}
#[cfg(target_os = "macos")]
mod package {
    pub const RUNTIME_VERSION: &str = "mac-r1";
    pub const RUNTIME_URL: &str = "https://github.com/1010323691/AniNest/releases/download/vfi-runtime-mac-r1/aninest-vfi-runtime-mac-r1-macos-arm64.zip";
    pub const RUNTIME_SHA256: &str = "e75cb019431cee5fe8e02b9f9fb672c5b8b38c89c47a3419a3289489f4e232ce";
    pub const RUNTIME_SIZE: u64 = 79_745_652;
    pub const RUNTIME_DISK: u64 = 182_349_824;
}
pub use package::*;
/// 指向本地 zip 时直接从它安装、不校验哈希（开发测试或离线环境用）
pub const RUNTIME_ZIP_ENV: &str = "ANINEST_VFI_RUNTIME_ZIP";
/// zip 根目录里的版本标记：解压完整且版本一致才算装好
const MARKER: &str = "aninest-vfi-runtime.txt";

const FSR_SHADER: &str = include_str!("shaders/AMD_FSR_rgb_RT.glsl");
const INTERP_VPY: &str = include_str!("interp.vpy");
/// 中间帧后处理（C+）的参数，含义见 interp.vpy；取值来自实验调参（静止像素误差降到约 1/3，运动区不受影响）
const ENHANCE_STATIC_PIX: &str = "2,6,1,1,4,24,2,128";
const ENHANCE_DETAIL: &str = "8,24,1";

/// 插帧运行环境的状态（设置页显示）
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum RuntimeStatus {
    /// 不是 Windows，也不是 macOS 15+ 的 Apple 芯片 Mac：插帧不可用
    Unsupported,
    /// 未安装；`download` 为下载大小，`disk` 为解压后大小（字节）
    Missing {
        download: u64,
        disk: u64,
    },
    Installing {
        downloaded: u64,
        total: u64,
    },
    Ready {
        disk: u64,
    },
    Failed {
        message: String,
    },
}

#[derive(Default)]
struct Job {
    progress: Option<(u64, u64)>,
    error: Option<String>,
}

/// 插帧运行环境的安装任务状态（同一时刻只装一份）
#[derive(Default)]
pub struct Runtime {
    job: Mutex<Job>,
}

pub fn runtime_root(data_root: &Path) -> PathBuf {
    data_root.join("vfi-runtime")
}

pub fn runtime_dir(data_root: &Path) -> PathBuf {
    runtime_root(data_root).join(RUNTIME_VERSION)
}

pub fn runtime_ready(data_root: &Path) -> bool {
    std::fs::read_to_string(runtime_dir(data_root).join(MARKER)).is_ok_and(|v| v.trim() == RUNTIME_VERSION)
}

/// 这台机器能否插帧：Windows，或 macOS 15 及以上的 Apple 芯片（CoreML 模型与组件里的 mpv 都要求 macOS 15）
pub fn supported() -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        macos_at_least(15)
    }
    #[cfg(not(any(windows, all(target_os = "macos", target_arch = "aarch64"))))]
    {
        false
    }
}

/// 是否为 Apple 芯片且系统主版本不低于 `major`（官方 mpv 构建与 CoreML 模型的要求）；其他平台恒为 false
pub fn macos_at_least(major: u32) -> bool {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        mac::os_major().is_some_and(|v| v >= major)
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        let _ = major;
        false
    }
}

/// 组件里的 mpv（macOS）：开插帧时用它播放；用户没装 mpv 时也可以拿它兜底
pub fn bundled_mpv(data_root: &Path) -> Option<PathBuf> {
    if !cfg!(target_os = "macos") || !runtime_ready(data_root) {
        return None;
    }
    Some(runtime_dir(data_root).join("mpv.app/Contents/MacOS/mpv")).filter(|p| p.is_file())
}

#[cfg(target_os = "macos")]
mod mac {
    use std::path::{Path, PathBuf};

    /// 系统主版本号，读 SystemVersion.plist 的 ProductVersion
    #[cfg(target_arch = "aarch64")]
    pub fn os_major() -> Option<u32> {
        let plist = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").ok()?;
        let after = plist.split("<key>ProductVersion</key>").nth(1)?;
        let value = after.split("<string>").nth(1)?.split("</string>").next()?;
        value.trim().split('.').next()?.parse().ok()
    }

    pub fn python(rt: &Path) -> PathBuf {
        rt.join("python/bin/python3.12")
    }

    pub fn vsscript(rt: &Path) -> PathBuf {
        rt.join("python/lib/python3.12/site-packages/vapoursynth/libvsscript.dylib")
    }

    /// VSScript 靠 `$XDG_CONFIG_HOME/vapoursynth/vapoursynth.toml` 找到 Python：键是 libvsscript 的路径，
    /// 值是 [Python 可执行文件, 含 Python 符号的文件, 可执行文件的修改时间]（可移植 CPython 是静态链接，后两项同一个文件）。
    /// 组件解压后修改时间会变，每次启动播放器按实际值写一遍。返回要设给 mpv 的 XDG_CONFIG_HOME
    pub fn write_vs_config(rt: &Path) -> crate::core::AppResult<PathBuf> {
        let py = python(rt);
        let mtime = std::fs::metadata(&py)?
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let q = |p: &Path| format!("\"{}\"", p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""));
        let line = format!("{} = [{},{},\"{mtime}\"]\n", q(&vsscript(rt)), q(&py), q(&py));
        let xdg = rt.join("xdg");
        super::write_if_changed(&xdg.join("vapoursynth").join("vapoursynth.toml"), &line)?;
        Ok(xdg)
    }
}

impl Runtime {
    fn job(&self) -> std::sync::MutexGuard<'_, Job> {
        self.job.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn status(&self, data_root: &Path) -> RuntimeStatus {
        if !supported() {
            return RuntimeStatus::Unsupported;
        }
        let job = self.job();
        if let Some((downloaded, total)) = job.progress {
            return RuntimeStatus::Installing { downloaded, total };
        }
        if runtime_ready(data_root) {
            return RuntimeStatus::Ready { disk: RUNTIME_DISK };
        }
        match &job.error {
            Some(message) => RuntimeStatus::Failed { message: message.clone() },
            None => RuntimeStatus::Missing {
                download: RUNTIME_SIZE,
                disk: RUNTIME_DISK,
            },
        }
    }

    /// 开始后台安装；已装好或正在装时什么也不做
    #[cfg(any(windows, target_os = "macos"))]
    pub fn install(&self, host: &Host) -> AppResult<()> {
        if !supported() {
            return Err(crate::core::AppError::Platform("插帧需要 Windows，或 macOS 15 及以上的 Apple 芯片 Mac".into()));
        }
        if runtime_ready(&host.paths.root) {
            return Ok(());
        }
        {
            let mut job = self.job();
            if job.progress.is_some() {
                return Ok(());
            }
            *job = Job {
                progress: Some((0, RUNTIME_SIZE)),
                error: None,
            };
        }
        host.emit(EVENT_ENHANCE_CHANGED);
        let host = host.clone();
        Host::spawn(async move {
            let result = install::run(&host).await;
            {
                let mut job = host.player.runtime.job();
                job.progress = None;
                job.error = result.as_ref().err().map(ToString::to_string);
            }
            match result {
                Ok(()) => tracing::info!(version = RUNTIME_VERSION, "插帧运行环境已安装"),
                Err(e) => tracing::warn!(error = %e, "插帧运行环境安装失败"),
            }
            host.emit(EVENT_ENHANCE_CHANGED);
        });
        Ok(())
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn install(&self, _host: &crate::core::host::Host) -> AppResult<()> {
        Err(crate::core::AppError::Platform("插帧需要 Windows，或 macOS 15 及以上的 Apple 芯片 Mac".into()))
    }

    pub fn is_installing(&self) -> bool {
        self.job().progress.is_some()
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn set_progress(&self, downloaded: u64, total: u64) {
        let mut job = self.job();
        if job.progress.is_some() {
            job.progress = Some((downloaded, total));
        }
    }

    /// 删除已安装的运行环境。播放器正在用它时 Windows 删不掉 DLL，由调用方先关闭播放器
    pub fn remove(&self, data_root: &Path) -> AppResult<()> {
        if self.is_installing() {
            return Err(crate::core::AppError::Conflict("插帧组件正在安装，请稍后再试".into()));
        }
        // 先删版本标记：中途删不动某个文件时也不会被当成「已安装」
        let _ = std::fs::remove_file(runtime_dir(data_root).join(MARKER));
        let root = runtime_root(data_root);
        if root.exists() {
            std::fs::remove_dir_all(&root)?;
        }
        self.job().error = None;
        Ok(())
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod install {
    use std::io::Write;
    use std::time::{Duration, Instant};

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::core::AppError;

    pub(super) async fn run(host: &Host) -> AppResult<()> {
        let root = runtime_root(&host.paths.root);
        std::fs::create_dir_all(&root)?;
        let (zip, from_download) = match std::env::var_os(RUNTIME_ZIP_ENV).map(PathBuf::from).filter(|p| p.is_file()) {
            Some(local) => {
                tracing::info!(path = %local.display(), "从本地 zip 安装插帧运行环境");
                (local, false)
            }
            None => {
                let part = root.join(format!("{RUNTIME_VERSION}.zip.part"));
                let result = download(host, &part).await;
                if result.is_err() {
                    let _ = std::fs::remove_file(&part);
                }
                result?;
                (part, true)
            }
        };
        let (dest, tmp) = (runtime_dir(&host.paths.root), root.join(format!("{RUNTIME_VERSION}.tmp")));
        let extract = {
            let (zip, tmp) = (zip.clone(), tmp.clone());
            tokio::task::spawn_blocking(move || extract(&zip, &tmp))
                .await
                .map_err(|e| AppError::Platform(format!("解压插帧组件失败：{e}")))?
        };
        if from_download {
            let _ = std::fs::remove_file(&zip);
        }
        if let Err(e) = extract {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
        if std::fs::read_to_string(tmp.join(MARKER)).map(|v| v.trim().to_owned()).ok().as_deref() != Some(RUNTIME_VERSION) {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(AppError::Platform("插帧组件版本不符，请更新 AniNest 后重试".into()));
        }
        if dest.exists() {
            std::fs::remove_dir_all(&dest)?;
        }
        std::fs::rename(&tmp, &dest)?;
        // 旧版本运行环境不再使用
        for entry in std::fs::read_dir(&root)?.flatten() {
            if entry.path() != dest && entry.path().is_dir() {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        if let Err(e) = warm_up(&dest).await {
            // 跑不起来的组件不留着：设置页显示失败与重试，而不是「已安装」后每次播放都没有画面
            let _ = std::fs::remove_dir_all(&dest);
            return Err(e);
        }
        Ok(())
    }

    /// 预热：用运行环境跑几帧 RIFE，同时检验这台机器能否运行插帧。
    /// Windows：显卡驱动第一次编译 RIFE 的 Vulkan 着色器要好几秒（实测首次播放前几秒丢帧近半），编译结果由驱动缓存，
    /// 装完先跑一遍，用户第一次播放就不卡；没有 Vulkan 驱动时这里就会失败。
    /// macOS：CoreML 第一次在 GPU 上加载模型要编译，结果由系统缓存，同样先跑一遍
    async fn warm_up(dir: &Path) -> AppResult<()> {
        #[cfg(windows)]
        const SCRIPT: &str = "import os, vapoursynth as vs\n\
            c = vs.core\n\
            p = os.path.join(os.path.dirname(os.path.abspath(vs.__file__)), '..', '..', '..', 'vs-plugins')\n\
            c.std.LoadPlugin(os.path.join(p, 'librife.dll'))\n\
            clip = c.std.BlankClip(format=vs.RGBS, width=1280, height=720, length=4, color=[0.2, 0.4, 0.6])\n\
            out = c.rife.RIFE(clip, model_path=os.path.join(p, 'models', 'rife-v4.6_ensembleFalse'), gpu_thread=4)\n\
            out.get_frame(1)\n";
        #[cfg(target_os = "macos")]
        const SCRIPT: &str = "import os, sys, vapoursynth as vs\n\
            c = vs.core\n\
            p = os.path.join(sys.argv[1], 'vs-plugins')\n\
            c.std.LoadPlugin(os.path.join(p, 'librifeml.dylib'))\n\
            clip = c.std.BlankClip(format=vs.RGBS, width=1280, height=720, length=4, color=[0.2, 0.4, 0.6])\n\
            out = c.rifeml.RIFE(clip, model=os.path.join(p, 'models', 'rife-v4.6.mlmodelc'), sc=0)\n\
            out.get_frame(1)\n";
        let started = Instant::now();
        #[cfg(windows)]
        let mut cmd = {
            let mut cmd = tokio::process::Command::new(dir.join("python.exe"));
            cmd.args(["-I", "-c", SCRIPT]).creation_flags(0x0800_0000); // CREATE_NO_WINDOW：不闪出控制台窗口
            cmd
        };
        #[cfg(target_os = "macos")]
        let mut cmd = {
            let mut cmd = tokio::process::Command::new(super::mac::python(dir));
            cmd.args(["-I", "-c", SCRIPT]).arg(dir);
            cmd
        };
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let fail = |detail: String| {
            tracing::warn!(%detail, "插帧预热失败");
            AppError::Platform(if cfg!(windows) {
                "插帧组件无法在这台电脑上运行：显卡可能不支持 Vulkan，或显卡驱动过旧（详情见日志）".into()
            } else {
                "插帧组件无法在这台 Mac 上运行（详情见日志）".into()
            })
        };
        match tokio::time::timeout(Duration::from_secs(180), cmd.output()).await {
            Ok(Ok(out)) if out.status.success() => {
                tracing::info!(secs = started.elapsed().as_secs_f32(), "插帧预热完成");
                Ok(())
            }
            Ok(Ok(out)) => Err(fail(String::from_utf8_lossy(&out.stderr).into_owned())),
            Ok(Err(e)) => Err(fail(e.to_string())),
            Err(_) => Err(fail("超时".into())),
        }
    }

    async fn download(host: &Host, part: &Path) -> AppResult<()> {
        let resp = host
            .http
            .download_client()
            .get(RUNTIME_URL)
            .timeout(Duration::from_secs(30 * 60))
            .send()
            .await
            .map_err(|e| AppError::Network(format!("下载插帧组件失败：{e}")))?;
        if !resp.status().is_success() {
            return Err(AppError::Network(format!("下载插帧组件失败（{}）", resp.status())));
        }
        let total = resp.content_length().unwrap_or(RUNTIME_SIZE);
        let mut resp = resp;
        let mut file = std::fs::File::create(part)?;
        let mut hasher = Sha256::new();
        let (mut done, mut last_emit) = (0u64, Instant::now());
        while let Some(chunk) = resp.chunk().await.map_err(|e| AppError::Network(format!("下载插帧组件中断：{e}")))? {
            if host.cancel_token().is_cancelled() {
                return Err(AppError::Cancelled);
            }
            hasher.update(&chunk);
            file.write_all(&chunk)?;
            done += chunk.len() as u64;
            if done > RUNTIME_SIZE * 2 {
                return Err(AppError::Network("下载的插帧组件大小异常".into()));
            }
            if last_emit.elapsed() >= Duration::from_millis(500) {
                last_emit = Instant::now();
                host.player.runtime.set_progress(done, total);
                host.emit(EVENT_ENHANCE_CHANGED);
            }
        }
        file.flush()?;
        drop(file);
        let digest: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if digest != RUNTIME_SHA256 {
            return Err(AppError::Network("插帧组件校验失败（文件不完整或被篡改），请重试".into()));
        }
        host.player.runtime.set_progress(total, total);
        host.emit(EVENT_ENHANCE_CHANGED);
        Ok(())
    }

    fn extract(zip: &Path, dest: &Path) -> AppResult<()> {
        if dest.exists() {
            std::fs::remove_dir_all(dest)?;
        }
        let file = std::fs::File::open(zip)?;
        let mut archive = ::zip::ZipArchive::new(file).map_err(|e| AppError::Platform(format!("插帧组件压缩包损坏：{e}")))?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| AppError::Platform(format!("插帧组件压缩包损坏：{e}")))?;
            // enclosed_name 拒绝绝对路径与 ..，防止解压到目标目录之外
            let Some(rel) = entry.enclosed_name() else { continue };
            let out = dest.join(&rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out)?;
                continue;
            }
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            #[cfg(unix)]
            {
                use std::io::Read;
                use std::os::unix::fs::PermissionsExt;
                let mode = entry.unix_mode().unwrap_or(0o644);
                if mode & 0o170_000 == 0o120_000 {
                    // 符号链接：只接受指向压缩包内部的相对路径
                    let mut target = String::new();
                    entry.read_to_string(&mut target)?;
                    if !link_stays_inside(&rel, Path::new(&target)) {
                        return Err(AppError::Platform(format!("插帧组件压缩包含有指向外部的链接：{}", rel.display())));
                    }
                    let _ = std::fs::remove_file(&out);
                    std::os::unix::fs::symlink(&target, &out)?;
                    continue;
                }
                let mut f = std::fs::File::create(&out)?;
                std::io::copy(&mut entry, &mut f)?;
                // 保留可执行位（mpv、python、动态库）
                std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode & 0o755 | 0o644))?;
            }
            #[cfg(not(unix))]
            {
                let mut f = std::fs::File::create(&out)?;
                std::io::copy(&mut entry, &mut f)?;
            }
        }
        Ok(())
    }

    /// 链接 `rel`（压缩包内的相对路径）指向 `target` 时，解析后是否仍在压缩包内
    #[cfg(unix)]
    pub(super) fn link_stays_inside(rel: &Path, target: &Path) -> bool {
        use std::path::Component;
        if target.is_absolute() {
            return false;
        }
        let mut depth: i64 = rel.parent().map(|p| p.components().count() as i64).unwrap_or(0);
        for c in target.components() {
            match c {
                Component::ParentDir => depth -= 1,
                Component::Normal(_) => depth += 1,
                Component::CurDir => {}
                _ => return false,
            }
            if depth < 0 {
                return false;
            }
        }
        true
    }
}

/// 本次启动播放器要加的画质增强参数与环境变量
#[derive(Debug, Default)]
pub struct Launch {
    pub args: Vec<String>,
    pub env: Vec<(&'static str, OsString)>,
    /// 插帧要把硬解的帧拷回内存交给 VapourSynth：硬件解码改用 copy-back 模式
    pub copy_back: bool,
    /// 开了插帧但组件没装好：播放开始后在画面上提示一次
    pub notice: Option<&'static str>,
    /// 改用这个 mpv 播放（macOS 开插帧时用组件里带 VapourSynth 支持的 mpv）
    pub binary: Option<PathBuf>,
}

/// `config_dir`：播放器专用配置目录（着色器与插帧脚本写在这里）；`data_root`：应用数据目录（插帧运行环境所在）
pub fn prepare(s: &PlayerSettings, config_dir: &Path, data_root: &Path) -> AppResult<Launch> {
    let mut out = Launch::default();
    if s.upscale {
        let shader = write_if_changed(&config_dir.join("shaders").join("aninest-fsr.glsl"), FSR_SHADER)?;
        out.args.push(format!("--glsl-shaders-append={}", shader.display()));
        out.args.push(format!("--glsl-shader-opts=SHARP={}", s.upscale_sharpness.shader_value()));
    }
    if s.interpolation {
        if supported() && runtime_ready(data_root) && (!cfg!(target_os = "macos") || bundled_mpv(data_root).is_some()) {
            let vpy = write_if_changed(&config_dir.join("aninest-interp.vpy"), INTERP_VPY)?;
            let rt = runtime_dir(data_root);
            platform_env(&rt, &mut out)?;
            out.env.push(("VFI_C_HEIGHT", s.interpolation_height.pixels().to_string().into()));
            let (pix, detail) = if s.interpolation_enhance {
                (ENHANCE_STATIC_PIX, ENHANCE_DETAIL)
            } else {
                ("0", "0")
            };
            out.env.push(("VFI_C_STATIC_PIX", pix.into()));
            out.env.push(("VFI_C_DETAIL", detail.into()));
            out.args.push(vf_arg(&vpy));
            out.copy_back = true;
        } else if supported() {
            out.notice = Some("插帧组件尚未就绪，本次按原帧率播放（在设置的「画质增强」里查看）");
        }
    }
    Ok(out)
}

/// 让 mpv 找到运行环境里的 VSScript 与插件
#[cfg(windows)]
fn platform_env(rt: &Path, out: &mut Launch) -> AppResult<()> {
    let vs_dir = rt.join("Lib").join("site-packages").join("vapoursynth");
    out.env.push(("VSSCRIPT_PATH", vs_dir.join("vsscript.dll").into_os_string()));
    // vsscript.dll 依赖 python314.dll：运行环境目录放在 PATH 最前
    let mut dirs = vec![rt.to_path_buf(), vs_dir];
    dirs.extend(
        std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .unwrap_or_default(),
    );
    if let Ok(path) = std::env::join_paths(dirs) {
        out.env.push(("PATH", path));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn platform_env(rt: &Path, out: &mut Launch) -> AppResult<()> {
    let xdg = mac::write_vs_config(rt)?;
    out.env.push(("VSSCRIPT_PATH", mac::vsscript(rt).into_os_string()));
    // mpv 用 --config-dir 指定配置目录，不受 XDG_CONFIG_HOME 影响；这里只给 VSScript 找配置用
    out.env.push(("XDG_CONFIG_HOME", xdg.into_os_string()));
    out.env.push(("VFI_C_PLUGINS", rt.join("vs-plugins").into_os_string()));
    out.binary = Some(rt.join("mpv.app/Contents/MacOS/mpv"));
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform_env(_rt: &Path, _out: &mut Launch) -> AppResult<()> {
    Ok(())
}

/// `--vf=vapoursynth=file=%字节数%路径`：mpv 选项值里的路径可能含冒号和逗号，用长度前缀转义
fn vf_arg(vpy: &Path) -> String {
    let p = vpy.to_string_lossy().replace('\\', "/");
    format!("--vf=vapoursynth=file=%{}%{p}:buffered-frames=8:concurrent-frames=8", p.len())
}

fn write_if_changed(path: &Path, content: &str) -> AppResult<PathBuf> {
    if std::fs::read_to_string(path).ok().as_deref() != Some(content) {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, content)?;
    }
    Ok(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{InterpolationHeight, UpscaleSharpness};

    #[test]
    fn vf_arg_escapes_path_by_byte_length() {
        let arg = vf_arg(Path::new(r"C:\Users\张三\AppData\interp.vpy"));
        let p = "C:/Users/张三/AppData/interp.vpy";
        assert_eq!(arg, format!("--vf=vapoursynth=file=%{}%{p}:buffered-frames=8:concurrent-frames=8", p.len()));
        assert_ne!(p.len(), p.chars().count(), "长度按字节而不是字符计");
    }

    #[test]
    fn upscale_only_adds_shader_args() {
        let tmp = tempfile::tempdir().expect("tmp");
        let s = PlayerSettings {
            upscale: true,
            upscale_sharpness: UpscaleSharpness::High,
            ..PlayerSettings::default()
        };
        let l = prepare(&s, tmp.path(), tmp.path()).expect("prepare");
        assert!(l.args.iter().any(|a| a.starts_with("--glsl-shaders-append=")));
        assert!(l.args.contains(&"--glsl-shader-opts=SHARP=0".to_owned()));
        assert!(tmp.path().join("shaders/aninest-fsr.glsl").is_file());
        assert!(!l.copy_back && l.env.is_empty() && l.notice.is_none());
    }

    #[test]
    fn interpolation_needs_installed_runtime() {
        let tmp = tempfile::tempdir().expect("tmp");
        let s = PlayerSettings {
            interpolation: true,
            ..PlayerSettings::default()
        };
        let l = prepare(&s, tmp.path(), tmp.path()).expect("prepare");
        assert!(l.args.is_empty() && !l.copy_back && l.binary.is_none(), "没装运行环境时不加插帧参数");
        assert_eq!(l.notice.is_some(), supported());

        std::fs::create_dir_all(runtime_dir(tmp.path())).expect("mkdir");
        std::fs::write(runtime_dir(tmp.path()).join(MARKER), RUNTIME_VERSION).expect("marker");
        let s = PlayerSettings {
            interpolation_height: InterpolationHeight::Source,
            interpolation_enhance: false,
            ..s
        };
        if cfg!(target_os = "macos") {
            // VSScript 配置要读 Python 可执行文件的修改时间
            for f in ["python/bin/python3.12", "mpv.app/Contents/MacOS/mpv"] {
                let p = runtime_dir(tmp.path()).join(f);
                std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
                std::fs::write(&p, "").expect("stub");
            }
        }
        let l = prepare(&s, tmp.path(), tmp.path()).expect("prepare");
        if supported() {
            assert!(l.copy_back && l.notice.is_none());
            assert!(l.args.iter().any(|a| a.starts_with("--vf=vapoursynth=file=%")));
            let env = |k: &str| l.env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string_lossy().into_owned());
            assert_eq!(env("VFI_C_HEIGHT").as_deref(), Some("0"));
            assert_eq!(env("VFI_C_STATIC_PIX").as_deref(), Some("0"), "关闭 C+ 时不做后处理");
            if cfg!(windows) {
                assert!(env("VSSCRIPT_PATH").is_some_and(|p| p.ends_with("vsscript.dll")));
                assert!(l.binary.is_none());
            } else {
                assert!(env("VSSCRIPT_PATH").is_some_and(|p| p.ends_with("libvsscript.dylib")));
                assert!(l.binary.as_ref().is_some_and(|b| b.ends_with("mpv.app/Contents/MacOS/mpv")));
                let xdg = env("XDG_CONFIG_HOME").expect("xdg");
                let toml = std::fs::read_to_string(Path::new(&xdg).join("vapoursynth/vapoursynth.toml")).expect("toml");
                assert!(toml.contains("libvsscript.dylib\" = [") && toml.contains("python3.12"), "{toml}");
            }
        }
    }

    #[cfg(all(unix, any(windows, target_os = "macos")))]
    #[test]
    fn rejects_links_outside_archive() {
        use super::install::link_stays_inside;
        let rel = Path::new("python/bin/python3");
        assert!(link_stays_inside(rel, Path::new("python3.12")));
        assert!(link_stays_inside(rel, Path::new("../lib/libpython3.12.dylib")));
        assert!(!link_stays_inside(rel, Path::new("../../../etc/passwd")));
        assert!(!link_stays_inside(rel, Path::new("/etc/passwd")));
    }
}
