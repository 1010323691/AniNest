//! 播放页字幕（服务端版与桌面版共用）：浏览器 / WebView既读不到视频旁的外挂字幕，也渲染不了 MKV 内封字幕。
//!
//! - 外挂字幕：视频同名前缀的 `.ass/.ssa/.srt/.vtt`（与 mpv 的 `--sub-auto` 一致）
//! - 内封文字字幕与字体附件：用 ffmpeg / ffprobe 抽取（找不到时只提供外挂字幕），结果缓存到 `cache/subtitles`
//! - ASS 原样交给网页端的 JASSUB（libass）渲染；SRT/VTT 转成 WebVTT 交给原生 `<track>`
//!
//! 找 ffmpeg：环境变量 `ANINEST_FFMPEG`（ffmpeg 可执行文件路径，ffprobe 取同目录）→ 随应用分发的
//! `ffmpeg/`（Windows 桌面版，scripts/fetch-ffmpeg.ps1）→ PATH → macOS 上 Homebrew 的安装位置。

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::core::{AppError, AppResult};
use crate::library::fsutil::{ext_of, long_path, subtitle_lang};

pub const FFMPEG_ENV: &str = "ANINEST_FFMPEG";
/// 抽取内封字幕要把整个文件读一遍：网络盘上的大文件给足时间
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(180);
const TEXT_SUBTITLE_EXTS: &[&str] = &["ass", "ssa", "srt", "vtt"];
const FONT_EXTS: &[&str] = &["ttf", "otf", "ttc", "woff", "woff2"];

/// 同时只跑一个抽取任务，免得 NAS 上多个 ffmpeg 一起读盘
static EXTRACT_LOCK: Mutex<()> = Mutex::const_new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// ASS/SSA：网页端用 JASSUB 渲染
    Ass,
    /// WebVTT：网页端用原生 `<track>`
    Vtt,
}

impl Format {
    pub fn content_type(self) -> &'static str {
        match self {
            Format::Ass => "text/x-ssa; charset=utf-8",
            Format::Vtt => "text/vtt; charset=utf-8",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    /// `x<n>`：第 n 个外挂字幕；`e<n>`：容器里的第 n 条流
    pub id: String,
    pub label: String,
    /// BCP 47 标签（`zh-Hans`、`zh-Hant`、`ja`…）或容器里的语言代码，识别不出为空
    pub lang: Option<String>,
    pub format: Format,
    pub embedded: bool,
    /// 容器里标记为默认的轨道
    pub default: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FontRef {
    /// 字体家族名（JASSUB 的 defaultFont / availableFonts 键）
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleFonts {
    /// 服务器上的中文字体：ASS 指定的字体都找不到时用它，否则中文会显示成方块
    pub fallback: Option<FontRef>,
    /// MKV 里附带的字体（字幕组打包的特效字体）
    pub attachments: Vec<String>,
}

/// 随应用分发的 ffmpeg 所在目录（桌面版启动时设置）
static BUNDLED_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 桌面版：记下资源目录里的 `ffmpeg/`，没有这个目录时不记
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub fn use_bundled_tools(resource_dir: &Path) {
    let dir = resource_dir.join("ffmpeg");
    if dir.is_dir() {
        let _ = BUNDLED_DIR.set(dir);
    }
}

pub struct Tools {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

impl Tools {
    pub fn locate() -> Option<Self> {
        let exe = |name: &str| if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() };
        if let Some(ffmpeg) = std::env::var_os(FFMPEG_ENV).map(PathBuf::from).filter(|p| p.is_file()) {
            let ffprobe = ffmpeg.with_file_name(exe("ffprobe"));
            return ffprobe.is_file().then_some(Self { ffmpeg, ffprobe });
        }
        // 从访达启动的 macOS 应用拿不到终端的 PATH：补上 Homebrew 的常见位置
        let mut dirs: Vec<PathBuf> = BUNDLED_DIR.get().cloned().into_iter().collect();
        dirs.extend(
            std::env::var_os("PATH")
                .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
                .unwrap_or_default(),
        );
        if cfg!(target_os = "macos") {
            dirs.extend([PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")]);
        }
        // ffmpeg 与 ffprobe 取同一个目录里的，免得版本不一致
        dirs.into_iter().find_map(|d| {
            let (ffmpeg, ffprobe) = (d.join(exe("ffmpeg")), d.join(exe("ffprobe")));
            (ffmpeg.is_file() && ffprobe.is_file()).then_some(Self { ffmpeg, ffprobe })
        })
    }
}

/// 视频旁的外挂文字字幕：`<视频名>.*.ass` 等，按文件名排序
fn external(video: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (video.parent(), video.file_stem().map(|s| s.to_string_lossy().into_owned())) else {
        return Vec::new();
    };
    let prefix = format!("{stem}.");
    let mut list: Vec<PathBuf> = std::fs::read_dir(long_path(dir))
        .map(|rd| {
            rd.flatten()
                .map(|e| dir.join(e.file_name()))
                .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&prefix)))
                .filter(|p| ext_of(p).is_some_and(|e| TEXT_SUBTITLE_EXTS.contains(&e.as_str())))
                .collect()
        })
        .unwrap_or_default();
    list.sort();
    list
}

fn external_track(n: usize, video: &Path, sub: &Path) -> Track {
    let name = sub.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stem_len = video.file_stem().map_or(0, |s| s.to_string_lossy().len());
    let tail = name.get(stem_len..).unwrap_or(&name);
    let ext = ext_of(sub).unwrap_or_default();
    let lang = subtitle_lang(tail).map(str::to_owned);
    // 标签用文件名里视频名之后的部分（如 `.简日双语.ass`），比语言代码更能区分同语言的多个字幕
    let label = tail.trim_start_matches('.').to_owned();
    Track {
        id: format!("x{n}"),
        label,
        lang,
        format: if matches!(ext.as_str(), "ass" | "ssa") { Format::Ass } else { Format::Vtt },
        embedded: false,
        default: false,
    }
}

#[derive(Debug, Deserialize)]
struct Probe {
    #[serde(default)]
    streams: Vec<ProbeStream>,
}

#[derive(Debug, Deserialize)]
struct ProbeStream {
    index: u32,
    #[serde(default)]
    codec_name: String,
    #[serde(default)]
    tags: std::collections::HashMap<String, String>,
    #[serde(default)]
    disposition: std::collections::HashMap<String, i64>,
}

/// 解析 ffprobe 的输出，只保留浏览器端能渲染的文字字幕（PGS 等图形字幕跳过）
fn parse_probe(json: &str) -> Vec<Track> {
    let Ok(probe) = serde_json::from_str::<Probe>(json) else { return Vec::new() };
    probe
        .streams
        .into_iter()
        .filter_map(|s| {
            let format = match s.codec_name.as_str() {
                "ass" | "ssa" => Format::Ass,
                "subrip" | "webvtt" | "mov_text" | "text" => Format::Vtt,
                _ => return None,
            };
            let tag = |k: &str| s.tags.iter().find(|(key, _)| key.eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_owned());
            let title = tag("title").filter(|t| !t.is_empty());
            let code = tag("language").filter(|l| !l.is_empty() && l != "und");
            // 很多字幕组只在轨道标题里写「简日双语」、不填语言标签：先从标题识别
            let lang = title.as_deref().and_then(subtitle_lang).map(str::to_owned).or(code.clone());
            let label = title.or(code).unwrap_or_else(|| format!("#{}", s.index));
            Some(Track {
                id: format!("e{}", s.index),
                label,
                lang,
                format,
                embedded: true,
                default: s.disposition.get("default").is_some_and(|d| *d == 1),
            })
        })
        .collect()
}

async fn run(cmd: &mut Command) -> AppResult<std::process::Output> {
    cmd.stdin(std::process::Stdio::null()).kill_on_drop(true);
    // Windows 桌面版是 GUI 程序：不加这个标志，每次调用 ffmpeg / ffprobe 都会闪出控制台窗口
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    tokio::time::timeout(EXTRACT_TIMEOUT, cmd.output())
        .await
        .map_err(|_| AppError::Platform("字幕抽取超时".into()))?
        .map_err(|e| AppError::Platform(format!("无法运行 ffmpeg：{e}")))
}

/// 一个视频可用的字幕：外挂在前，内封在后
pub async fn list(video: &Path) -> AppResult<Vec<Track>> {
    let v = video.to_path_buf();
    let mut tracks = tokio::task::spawn_blocking(move || external(&v).iter().enumerate().map(|(n, s)| external_track(n, &v, s)).collect::<Vec<_>>())
        .await
        .map_err(|e| AppError::Platform(e.to_string()))?;
    if let Some(tools) = Tools::locate() {
        let out = run(Command::new(&tools.ffprobe)
            .args([
                "-v",
                "error",
                "-select_streams",
                "s",
                "-show_entries",
                "stream=index,codec_name:stream_tags:stream_disposition=default",
                "-of",
                "json",
            ])
            .arg(video))
        .await;
        match out {
            Ok(o) if o.status.success() => tracks.extend(parse_probe(&String::from_utf8_lossy(&o.stdout))),
            Ok(o) => tracing::debug!(stderr = %String::from_utf8_lossy(&o.stderr), "ffprobe 失败"),
            Err(e) => tracing::debug!(error = %e, "ffprobe 失败"),
        }
    }
    Ok(tracks)
}

/// 缓存目录：按媒体 ID、大小与修改时间区分，文件换了版本自然失效
fn cache_dir(cache: &Path, media_id: i64, video: &Path) -> PathBuf {
    let meta = std::fs::metadata(long_path(video)).ok();
    let size = meta.as_ref().map_or(0, std::fs::Metadata::len);
    let mtime = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    cache.join("subtitles").join(format!("{media_id}-{size}-{mtime}"))
}

/// 取一条字幕的内容（UTF-8）
pub async fn load(cache: &Path, media_id: i64, video: &Path, id: &str) -> AppResult<(String, Format)> {
    if let Some(n) = id.strip_prefix('x').and_then(|n| n.parse::<usize>().ok()) {
        let v = video.to_path_buf();
        let sub = tokio::task::spawn_blocking(move || external(&v).into_iter().nth(n))
            .await
            .map_err(|e| AppError::Platform(e.to_string()))?
            .ok_or(AppError::NotFound)?;
        let raw = tokio::fs::read(long_path(&sub)).await?;
        let text = decode_text(&raw);
        return Ok(match ext_of(&sub).as_deref() {
            Some("ass" | "ssa") => (text, Format::Ass),
            Some("srt") => (srt_to_vtt(&text), Format::Vtt),
            _ => (text, Format::Vtt),
        });
    }
    let index: u32 = id.strip_prefix('e').and_then(|n| n.parse().ok()).ok_or(AppError::NotFound)?;
    let track = list(video).await?.into_iter().find(|t| t.id == id).ok_or(AppError::NotFound)?;
    let ext = if track.format == Format::Ass { "ass" } else { "vtt" };
    let dir = cache_dir(cache, media_id, video);
    let target = dir.join(format!("e{index}.{ext}"));
    if let Ok(text) = tokio::fs::read_to_string(&target).await {
        return Ok((text, track.format));
    }
    let tools = Tools::locate().ok_or_else(|| AppError::Platform("服务器上没有 ffmpeg，无法读取内封字幕".into()))?;
    let _lock = EXTRACT_LOCK.lock().await;
    tokio::fs::create_dir_all(&dir).await?;
    let tmp = dir.join(format!(".e{index}.{ext}.part"));
    let out = run(Command::new(&tools.ffmpeg)
        .args(["-v", "error", "-y", "-i"])
        .arg(video)
        .args(["-map", &format!("0:{index}"), "-f", if ext == "ass" { "ass" } else { "webvtt" }])
        .arg(&tmp))
    .await?;
    if !out.status.success() {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(AppError::Platform(format!("抽取字幕失败：{}", String::from_utf8_lossy(&out.stderr).trim())));
    }
    tokio::fs::rename(&tmp, &target).await?;
    Ok((tokio::fs::read_to_string(&target).await?, track.format))
}

/// 抽出 MKV 附带的字体，返回文件名
pub async fn attachments(cache: &Path, media_id: i64, video: &Path) -> AppResult<Vec<String>> {
    let dir = cache_dir(cache, media_id, video).join("fonts");
    let done = dir.join(".done");
    if !done.exists() {
        let Some(tools) = Tools::locate() else { return Ok(Vec::new()) };
        let _lock = EXTRACT_LOCK.lock().await;
        if !done.exists() {
            tokio::fs::create_dir_all(&dir).await?;
            // 附件文件名来自视频文件本身（不可信）：先用 ffprobe 列出，只保留安全的字体文件名，再按流序号逐个导出到缓存目录，
            // 不让 ffmpeg 直接按附件里的文件名写盘（可能含 `../`）
            let probe = run(Command::new(&tools.ffprobe)
                .args([
                    "-v",
                    "error",
                    "-select_streams",
                    "t",
                    "-show_entries",
                    "stream=index:stream_tags=filename,mimetype",
                    "-of",
                    "json",
                ])
                .arg(video))
            .await?;
            let wanted = font_attachments(&String::from_utf8_lossy(&probe.stdout));
            if !wanted.is_empty() {
                let mut cmd = Command::new(&tools.ffmpeg);
                cmd.args(["-v", "error", "-n"]);
                for (index, name) in &wanted {
                    cmd.arg(format!("-dump_attachment:{index}")).arg(dir.join(name));
                }
                // ffmpeg 抽完附件后会因为没有输出文件报错退出，不看退出码，以目录里的文件为准
                let _ = run(cmd.arg("-i").arg(video)).await?;
            }
            tokio::fs::write(&done, b"").await?;
        }
    }
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| is_font(n))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    Ok(names)
}

/// 已抽出的字体文件路径；名称必须是单级文件名
pub fn attachment_path(cache: &Path, media_id: i64, video: &Path, name: &str) -> Option<PathBuf> {
    if name.contains(['/', '\\']) || name.starts_with('.') || !is_font(name) {
        return None;
    }
    let p = cache_dir(cache, media_id, video).join("fonts").join(name);
    p.is_file().then_some(p)
}

/// 每个视频最多导出的字体附件数
const MAX_FONT_ATTACHMENTS: usize = 200;

/// 从 ffprobe 输出里挑出字体附件：（流序号, 安全的文件名）。文件名只取最后一段、不含路径分隔符、不以点开头、按扩展名判断是字体，重名的只留第一个
fn font_attachments(json: &str) -> Vec<(u32, String)> {
    let Ok(probe) = serde_json::from_str::<Probe>(json) else { return Vec::new() };
    let mut seen = std::collections::HashSet::new();
    probe
        .streams
        .into_iter()
        .filter_map(|s| {
            let raw = s
                .tags
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("filename"))
                .map(|(_, v)| v.trim().to_owned())?;
            let name = raw.rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
            let safe = !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', '\0', ':']) && is_font(&name);
            (safe && seen.insert(name.to_lowercase())).then_some((s.index, name))
        })
        .take(MAX_FONT_ATTACHMENTS)
        .collect()
}

fn is_font(name: &str) -> bool {
    ext_of(Path::new(name)).is_some_and(|e| FONT_EXTS.contains(&e.as_str()))
}

/// 服务器上可作后备的中文字体（家族名, 路径）。Docker 镜像装了文泉驿微米黑；
/// 也可以用 `ANINEST_SUB_FONT=<家族名>=<路径>` 指定
pub fn fallback_font() -> Option<(String, PathBuf)> {
    if let Some((name, path)) = std::env::var("ANINEST_SUB_FONT").ok().as_deref().and_then(|v| v.split_once('=')) {
        let p = PathBuf::from(path.trim());
        if p.is_file() && !name.trim().is_empty() {
            return Some((name.trim().to_owned(), p));
        }
    }
    const CANDIDATES: &[(&str, &str)] = &[
        ("WenQuanYi Micro Hei", "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc"),
        ("Noto Sans CJK SC", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
        ("Noto Sans CJK SC", "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"),
        ("PingFang SC", "/System/Library/Fonts/PingFang.ttc"),
        // 较新的 macOS 把苹方挪进了系统资源目录（路径随版本变），用固定位置的冬青黑体 / 黑体-简。
        // 名称须与字体文件里的家族名（name ID 1）一致，libass 按它匹配：冬青黑体的是「Hiragino Sans GB W3」
        ("Hiragino Sans GB W3", "/System/Library/Fonts/Hiragino Sans GB.ttc"),
        ("Heiti SC", "/System/Library/Fonts/STHeiti Medium.ttc"),
        ("Microsoft YaHei", "C:\\Windows\\Fonts\\msyh.ttc"),
    ];
    CANDIDATES.iter().map(|(n, p)| ((*n).to_owned(), PathBuf::from(p))).find(|(_, p)| p.is_file())
}

/// 字幕文件转 UTF-8：带 BOM 的 UTF-8 / UTF-16，否则按 UTF-8，不是合法 UTF-8 时按 GB18030（老字幕常见的 GBK）
pub fn decode_text(raw: &[u8]) -> String {
    if let Some(rest) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if raw.starts_with(&[0xFF, 0xFE]) {
        return encoding_rs::UTF_16LE.decode_with_bom_removal(raw).0.into_owned();
    }
    if raw.starts_with(&[0xFE, 0xFF]) {
        return encoding_rs::UTF_16BE.decode_with_bom_removal(raw).0.into_owned();
    }
    match std::str::from_utf8(raw) {
        Ok(s) => s.to_owned(),
        Err(_) => encoding_rs::GB18030.decode_without_bom_handling(raw).0.into_owned(),
    }
}

/// SRT → WebVTT：加文件头，时间里的逗号换成点
pub fn srt_to_vtt(srt: &str) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for line in srt.replace("\r\n", "\n").lines() {
        if line.contains("-->") {
            out.push_str(&line.replace(',', "."));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_external_subtitles_with_labels() {
        let tmp = tempfile::tempdir().expect("tmp");
        let video = tmp.path().join("番 - S01E01.mkv");
        for name in [
            "番 - S01E01.mkv",
            "番 - S01E01.zh-Hans.ass",
            "番 - S01E01.繁日双语.srt",
            "番 - S01E01.sup",
            "番 - S01E02.zh-Hans.ass",
        ] {
            std::fs::write(tmp.path().join(name), b"x").expect("w");
        }
        let subs = external(&video);
        assert_eq!(subs.len(), 2, "只要同名前缀的文字字幕：{subs:?}");
        let tracks: Vec<Track> = subs.iter().enumerate().map(|(n, s)| external_track(n, &video, s)).collect();
        assert_eq!(tracks[0].lang.as_deref(), Some("zh-Hans"));
        assert_eq!(tracks[0].format, Format::Ass);
        assert_eq!(tracks[1].label, "繁日双语.srt");
        assert_eq!(tracks[1].lang.as_deref(), Some("zh-Hant"));
        assert_eq!(tracks[1].format, Format::Vtt);
    }

    #[test]
    fn parses_probe_output() {
        let json = r#"{"streams":[
            {"index":2,"codec_name":"ass","tags":{"title":"简日双语"},"disposition":{"default":1}},
            {"index":3,"codec_name":"subrip","tags":{"language":"jpn"},"disposition":{"default":0}},
            {"index":4,"codec_name":"hdmv_pgs_subtitle","tags":{"language":"chi"}}
        ]}"#;
        let t = parse_probe(json);
        assert_eq!(t.len(), 2, "图形字幕跳过");
        assert_eq!((t[0].id.as_str(), t[0].lang.as_deref(), t[0].default), ("e2", Some("zh-Hans"), true));
        assert_eq!((t[1].label.as_str(), t[1].lang.as_deref(), t[1].format), ("jpn", Some("jpn"), Format::Vtt));
    }

    #[test]
    fn decodes_and_converts() {
        assert_eq!(decode_text(&[0xEF, 0xBB, 0xBF, b'a']), "a");
        assert_eq!(decode_text(&[0xFF, 0xFE, b'a', 0]), "a");
        // 「中文」的 GBK 编码
        assert_eq!(decode_text(&[0xD6, 0xD0, 0xCE, 0xC4]), "中文");
        let vtt = srt_to_vtt("1\r\n00:00:01,000 --> 00:00:02,500\r\n你好，世界\r\n");
        assert!(vtt.starts_with("WEBVTT\n\n1\n00:00:01.000 --> 00:00:02.500\n你好，世界"), "{vtt}");
    }

    #[test]
    fn picks_only_safe_font_attachments() {
        let json = r#"{"streams":[
            {"index":5,"tags":{"filename":"FZLanTing.ttf","mimetype":"font/ttf"}},
            {"index":6,"tags":{"filename":"../../etc/evil.ttf"}},
            {"index":7,"tags":{"filename":".hidden.otf"}},
            {"index":8,"tags":{"filename":"cover.jpg"}},
            {"index":9,"tags":{"filename":"fzlanting.TTF"}},
            {"index":10}
        ]}"#;
        assert_eq!(font_attachments(json), vec![(5, "FZLanTing.ttf".to_owned()), (6, "evil.ttf".to_owned())]);
    }

    #[test]
    fn rejects_font_paths_outside_cache() {
        let tmp = tempfile::tempdir().expect("tmp");
        let v = tmp.path().join("a.mkv");
        assert!(attachment_path(tmp.path(), 1, &v, "../x.ttf").is_none());
        assert!(attachment_path(tmp.path(), 1, &v, "a.exe").is_none());
    }
}
