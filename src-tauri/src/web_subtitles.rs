//! 播放页字幕（服务端版与桌面版共用）：浏览器 / WebView既读不到视频旁的外挂字幕，也渲染不了 MKV 内封字幕。
//!
//! - 外挂字幕：视频同名前缀的 `.ass/.ssa/.srt/.vtt`（与 mpv 的 `--sub-auto` 一致）
//! - MKV 内封文字字幕与字体附件：用 [`crate::mkv`] 直接解析容器取出，结果缓存到 `cache/subtitles`。
//!   一次扫描取出全部文字字幕轨；扫描时视频、音频数据只读块头就跳过
//! - ASS 原样交给网页端的 JASSUB（libass）渲染；SRT/VTT 转成 WebVTT 交给原生 `<track>`

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Weak};
use std::time::Duration;

use serde::Serialize;
use tokio::sync::Mutex;

use crate::core::{AppError, AppResult};
use crate::library::fsutil::{ext_of, long_path, subtitle_lang};
use crate::mkv;

const TEXT_SUBTITLE_EXTS: &[&str] = &["ass", "ssa", "srt", "vtt"];
const FONT_EXTS: &[&str] = &["ttf", "otf", "ttc", "woff", "woff2"];
/// 抽取完成标记（含「无此轨道」的情况），避免缺失轨道反复全盘扫描
const DONE_MARKER: &str = ".done";

/// 按文件缓存目录加锁：不同视频可并行抽取字幕，同一视频的并发请求只扫描一次
static EXTRACT_LOCKS: LazyLock<std::sync::Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> =
    LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));
/// 一次抽取的上限：网络盘卡住时读取不会返回，超时后放开锁（阻塞线程无法取消），其他视频的字幕照常可用
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(180);

fn extract_lock_for(dir: &Path) -> Arc<Mutex<()>> {
    let mut map = EXTRACT_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(lock) = map.get(dir).and_then(Weak::upgrade) {
        return lock;
    }
    if map.len() > 256 {
        map.retain(|_, v| v.strong_count() > 0);
    }
    let lock = Arc::new(Mutex::new(()));
    map.insert(dir.to_path_buf(), Arc::downgrade(&lock));
    lock
}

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

    fn ext(self) -> &'static str {
        match self {
            Format::Ass => "ass",
            Format::Vtt => "vtt",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    /// `x<n>`：第 n 个外挂字幕；`e<n>`：MKV 里编号（TrackNumber）为 n 的轨道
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

/// 在线播放：种子里与视频同名的文字字幕，`id` 由调用方给定；不是文字字幕时为空
pub fn sibling_track(id: String, video: &Path, sub: &Path) -> Option<Track> {
    ext_of(sub).filter(|e| TEXT_SUBTITLE_EXTS.contains(&e.as_str()))?;
    Some(Track {
        id,
        ..external_track(0, video, sub)
    })
}

/// 外挂字幕文件内容转成 UTF-8 的 ASS 或 WebVTT
pub fn convert_external(sub: &Path, raw: &[u8]) -> (String, Format) {
    let text = decode_text(raw);
    match ext_of(sub).as_deref() {
        Some("ass" | "ssa") => (text, Format::Ass),
        Some("srt") => (srt_to_vtt(&text), Format::Vtt),
        _ => (text, Format::Vtt),
    }
}

/// 解析 MKV 要读文件：放到阻塞线程池
async fn blocking<T, F>(f: F) -> AppResult<T>
where
    F: FnOnce() -> AppResult<T> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f).await.map_err(|e| AppError::Platform(e.to_string()))?
}

/// 在阻塞线程池里抽取，带超时
async fn extract<F>(f: F) -> AppResult<()>
where
    F: FnOnce() -> AppResult<()> + Send + 'static,
{
    tokio::time::timeout(EXTRACT_TIMEOUT, blocking(f))
        .await
        .map_err(|_| AppError::Platform("字幕抽取超时".into()))?
}

/// MKV 的头部信息；不是 MKV 或读不了时为 None（只是没有内封字幕，不算错误）
fn probe(video: &Path) -> Option<mkv::Info> {
    match mkv::probe(&long_path(video)) {
        Ok(info) => info,
        Err(e) => {
            tracing::debug!(error = %e, path = %video.display(), "读取 MKV 头部失败");
            None
        }
    }
}

fn embedded_track(t: &mkv::SubtitleTrack) -> Track {
    // 很多字幕组只在轨道标题里写「简日双语」、不填语言标签：先从标题识别
    let lang = t.name.as_deref().and_then(subtitle_lang).map(str::to_owned).or_else(|| t.language.clone());
    let label = t.name.clone().or_else(|| t.language.clone()).unwrap_or_else(|| format!("#{}", t.number));
    Track {
        id: format!("e{}", t.number),
        label,
        lang,
        format: match t.codec {
            mkv::TextCodec::Ass => Format::Ass,
            mkv::TextCodec::Plain => Format::Vtt,
        },
        embedded: true,
        default: t.default,
    }
}

/// 一个视频可用的字幕：外挂在前，内封在后
pub async fn list(video: &Path) -> AppResult<Vec<Track>> {
    let v = video.to_path_buf();
    blocking(move || {
        let mut tracks: Vec<Track> = external(&v).iter().enumerate().map(|(n, s)| external_track(n, &v, s)).collect();
        if let Some(info) = probe(&v) {
            tracks.extend(info.subtitles.iter().map(embedded_track));
        }
        Ok(tracks)
    })
    .await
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

/// 缓存里的一条内封字幕。文件名用 `t<编号>`，和以前按 ffmpeg 流序号命名的 `e<n>` 缓存区分开
fn track_file(dir: &Path, number: u64, format: Format) -> PathBuf {
    dir.join(format!("t{number}.{}", format.ext()))
}

async fn read_cached(dir: &Path, number: u64) -> Option<(String, Format)> {
    for format in [Format::Ass, Format::Vtt] {
        if let Ok(text) = tokio::fs::read_to_string(track_file(dir, number, format)).await {
            return Some((text, format));
        }
    }
    None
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
        return Ok(convert_external(&sub, &raw));
    }
    let number: u64 = id.strip_prefix('e').and_then(|n| n.parse().ok()).ok_or(AppError::NotFound)?;
    let dir = cache_dir(cache, media_id, video);
    if let Some(hit) = read_cached(&dir, number).await {
        return Ok(hit);
    }
    let done_marker = dir.join(DONE_MARKER);
    if tokio::fs::try_exists(&done_marker).await.unwrap_or(false) {
        // extract_all 先落盘各轨道文件再原子写入 .done；若 .done 刚出现，复查缓存即可避免与并发抽取竞态
        return read_cached(&dir, number).await.ok_or(AppError::NotFound);
    }
    let file_lock = extract_lock_for(&dir);
    let _lock = file_lock.lock().await;
    // 排队期间别的请求可能已经抽好了（或确认该轨道不存在）
    if let Some(hit) = read_cached(&dir, number).await {
        return Ok(hit);
    }
    if tokio::fs::try_exists(&done_marker).await.unwrap_or(false) {
        return read_cached(&dir, number).await.ok_or(AppError::NotFound);
    }
    let (v, d) = (video.to_path_buf(), dir.clone());
    extract(move || extract_all(&v, &d)).await?;
    read_cached(&dir, number).await.ok_or(AppError::NotFound)
}

/// 扫描一遍文件，把全部文字字幕轨写进缓存，并写入完成标记
fn extract_all(video: &Path, dir: &Path) -> AppResult<()> {
    let info = probe(video).ok_or(AppError::NotFound)?;
    std::fs::create_dir_all(dir)?;
    if !info.subtitles.is_empty() {
        let numbers: Vec<u64> = info.subtitles.iter().map(|t| t.number).collect();
        let started = std::time::Instant::now();
        let mut cues = mkv::read_subtitles(&long_path(video), &info, &numbers)?;
        tracing::info!(tracks = numbers.len(), ms = started.elapsed().as_millis() as u64, "已抽取内封字幕");
        for t in &info.subtitles {
            let list = cues.remove(&t.number).unwrap_or_default();
            let (text, format) = match t.codec {
                mkv::TextCodec::Ass => (to_ass(&t.private, &list), Format::Ass),
                mkv::TextCodec::Plain => (to_vtt(&list), Format::Vtt),
            };
            let tmp = dir.join(format!(".t{}.part", t.number));
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, track_file(dir, t.number, format))?;
        }
    }
    let tmp_done = dir.join(".done.part");
    std::fs::write(&tmp_done, b"ok")?;
    std::fs::rename(&tmp_done, dir.join(DONE_MARKER))?;
    Ok(())
}

/// ASS 时间：`H:MM:SS.cc`
fn ass_time(ns: i64) -> String {
    let cs = ns.max(0) / 10_000_000;
    format!("{}:{:02}:{:02}.{:02}", cs / 360_000, cs / 6000 % 60, cs / 100 % 60, cs % 100)
}

/// WebVTT 时间：`HH:MM:SS.mmm`
fn vtt_time(ns: i64) -> String {
    let ms = ns.max(0) / 1_000_000;
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

const ASS_EVENTS_FORMAT: &str = "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";

/// MKV 里的 ASS 还原成完整的 .ass：CodecPrivate 是文件头（到 `[Events]` 的 Format 行为止），
/// 每个数据块是 `ReadOrder,Layer,<其余字段>`，时间在块上。其余字段按文件头里的 Format 行解释
/// （通常是 `Style,Name,MarginL,MarginR,MarginV,Effect,Text`，但有的字幕自定义了列），所以原样保留，与 ffmpeg 的做法一致。
/// 按 ReadOrder 排回原文件的顺序（libass 按这个顺序叠放同层字幕）
pub fn to_ass(header: &[u8], cues: &[mkv::Cue]) -> String {
    let mut out = decode_text(header).replace("\r\n", "\n").trim_end().to_owned();
    if !out.to_ascii_lowercase().contains("[events]") {
        out.push_str("\n\n[Events]\n");
        out.push_str(ASS_EVENTS_FORMAT);
    }
    out.push('\n');
    let mut lines: Vec<(i64, i64, String)> = cues
        .iter()
        .filter_map(|c| {
            let text = decode_text(&c.data);
            let mut fields = text.trim_end_matches(['\r', '\n', '\0']).splitn(3, ',');
            let (order, layer, rest) = (fields.next()?, fields.next()?, fields.next()?);
            let order = order.trim().parse::<i64>().unwrap_or(i64::MAX);
            let end = c.start_ns.saturating_add(c.duration_ns.unwrap_or(0));
            let line = format!("Dialogue: {layer},{},{},{rest}", ass_time(c.start_ns), ass_time(end));
            Some((order, c.start_ns, line))
        })
        .collect();
    lines.sort_by_key(|(order, start, _)| (*order, *start));
    for (_, _, line) in lines {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// SRT 里常见的 ASS 特效标签（`{\an8}` 等），WebVTT 不认识，会原样显示出来
static ASS_OVERRIDE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\{\\[^}]*\}").expect("正则"));
/// WebVTT 能识别的标签（SRT 常用的粗体、斜体、下划线）；其余 `<` 与 `&` 转义，免得被当成标签或字符引用
static VTT_TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^</?[ibu]>").expect("正则"));

fn vtt_cue_text(text: &str) -> String {
    let text = ASS_OVERRIDE.replace_all(text, "");
    let mut out = String::with_capacity(text.len());
    for (i, ch) in text.char_indices() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' if !VTT_TAG.is_match(&text[i..]) => out.push_str("&lt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// SRT / WebVTT 轨的字幕块转成 WebVTT 文件。字幕里的空行会提前结束一条 cue，压成单个换行
pub fn to_vtt(cues: &[mkv::Cue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for c in cues {
        let text = vtt_cue_text(&decode_text(&c.data).replace("\r\n", "\n"));
        let mut text = text.trim_matches(['\n', '\0', ' ']).to_owned();
        while text.contains("\n\n") {
            text = text.replace("\n\n", "\n");
        }
        if text.is_empty() {
            continue;
        }
        let end = c.start_ns.saturating_add(c.duration_ns.unwrap_or(0));
        out.push_str(&format!("{} --> {}\n{text}\n\n", vtt_time(c.start_ns), vtt_time(end)));
    }
    out
}

/// 抽出 MKV 附带的字体，返回文件名
pub async fn attachments(cache: &Path, media_id: i64, video: &Path) -> AppResult<Vec<String>> {
    let dir = cache_dir(cache, media_id, video).join("fonts");
    let done = dir.join(".done");
    if !done.exists() {
        let file_lock = extract_lock_for(&dir);
        let _lock = file_lock.lock().await;
        if !done.exists() {
            let (v, d) = (video.to_path_buf(), dir.clone());
            extract(move || extract_fonts(&v, &d)).await?;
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

fn extract_fonts(video: &Path, dir: &Path) -> AppResult<()> {
    std::fs::create_dir_all(dir)?;
    if let Some(info) = probe(video) {
        let path = long_path(video);
        for (att, name) in font_attachments(&info.attachments) {
            match mkv::read_attachment(&path, att) {
                Ok(data) => {
                    let tmp = dir.join(format!(".{name}.part"));
                    std::fs::write(&tmp, data)?;
                    std::fs::rename(&tmp, dir.join(&name))?;
                }
                Err(e) => tracing::debug!(error = %e, name, "读取字体附件失败"),
            }
        }
    }
    std::fs::write(dir.join(".done"), b"")?;
    Ok(())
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

/// 挑出字体附件与安全的文件名。附件文件名来自视频文件本身（不可信）：只取最后一段、不含路径分隔符、
/// 不以点开头、按扩展名判断是字体，重名的（不分大小写）只留第一个
fn font_attachments(list: &[mkv::Attachment]) -> Vec<(&mkv::Attachment, String)> {
    let mut seen = std::collections::HashSet::new();
    list.iter()
        .filter(|a| a.len <= mkv::MAX_ATTACHMENT)
        .filter_map(|a| {
            let name = a.name.trim().rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
            let safe = !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', '\0', ':']) && !is_reserved_name(&name) && is_font(&name);
            (safe && seen.insert(name.to_lowercase())).then_some((a, name))
        })
        .take(MAX_FONT_ATTACHMENTS)
        .collect()
}

/// Windows 的保留设备名（`CON.ttf` 打开的是控制台设备而不是文件）
fn is_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit())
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
    fn picks_only_safe_font_attachments() {
        let att = |name: &str, len: u64| mkv::Attachment {
            name: name.to_owned(),
            mime: String::new(),
            offset: 0,
            len,
        };
        let list = vec![
            att("FZLanTing.ttf", 10),
            att("../../etc/evil.ttf", 10),
            att(".hidden.otf", 10),
            att("cover.jpg", 10),
            att("fzlanting.TTF", 10),
            att("huge.otf", mkv::MAX_ATTACHMENT + 1),
            att("NUL.ttf", 10),
            att("com1.otf", 10),
        ];
        let names: Vec<String> = font_attachments(&list).into_iter().map(|(_, n)| n).collect();
        assert_eq!(names, vec!["FZLanTing.ttf".to_owned(), "evil.ttf".to_owned()]);
    }

    #[test]
    fn rebuilds_ass_and_vtt() {
        let cue = |start_ns: i64, duration_ns: Option<i64>, data: &str| mkv::Cue {
            start_ns,
            duration_ns,
            data: data.as_bytes().to_vec(),
        };
        let header =
            "[Script Info]\r\nScriptType: v4.00+\r\n\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n";
        // 第二条先到（ReadOrder 1），排回原文件顺序；文本里的逗号保留
        let ass = to_ass(
            header.as_bytes(),
            &[
                cue(3_723_450_000_000, Some(1_000_000_000), "1,2,Default,,0,0,0,,后,有逗号"),
                cue(1_000_000_000, Some(2_500_000_000), "0,0,Default,,0,0,0,,{\\an8}前"),
                cue(0, None, "坏数据"),
            ],
        );
        assert!(
            ass.ends_with(
                "Effect, Text\nDialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,{\\an8}前\nDialogue: 2,1:02:03.45,1:02:04.45,Default,,0,0,0,,后,有逗号\n"
            ),
            "{ass}"
        );
        // 自定义 Format 行（列比标准的少）：ReadOrder、Layer 之后的字段原样保留
        let custom = to_ass(
            "[Events]\nFormat: Layer, Start, End, Style, Text\n".as_bytes(),
            &[cue(0, Some(15_000_000_000), "0,0,Default,第 02 集 简体字幕")],
        );
        assert!(
            custom.ends_with("Format: Layer, Start, End, Style, Text\nDialogue: 0,0:00:00.00,0:00:15.00,Default,第 02 集 简体字幕\n"),
            "{custom}"
        );
        // 没有 [Events] 段的文件头补上
        assert!(to_ass(b"[Script Info]\n", &[]).ends_with("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"));
        let vtt = to_vtt(&[
            cue(1_500_000_000, Some(2_000_000_000), "第一行\r\n\r\n第二行"),
            cue(5_000_000_000, Some(1), "  "),
        ]);
        assert_eq!(vtt, "WEBVTT\n\n00:00:01.500 --> 00:00:03.500\n第一行\n第二行\n\n");
        // ASS 特效标签去掉，粗斜体标签保留，其余 < 与 & 转义
        let vtt = to_vtt(&[cue(0, Some(1_000_000), "{\\an8}<i>A & B</i> <font color=red>x</font> 1<2")]);
        assert!(vtt.ends_with("<i>A &amp; B</i> &lt;font color=red>x&lt;/font> 1&lt;2\n\n"), "{vtt}");
    }

    #[tokio::test]
    async fn extracts_embedded_subtitles_and_fonts() {
        let tmp = tempfile::tempdir().expect("tmp");
        let video = tmp.path().join("番 - S01E01.mkv");
        std::fs::write(&video, mkv::tests::sample_mkv()).expect("w");
        let cache = tmp.path().join("cache");

        let tracks = list(&video).await.expect("list");
        let ids: Vec<(&str, &str, Option<&str>, Format)> = tracks.iter().map(|t| (t.id.as_str(), t.label.as_str(), t.lang.as_deref(), t.format)).collect();
        assert_eq!(
            ids,
            vec![("e2", "简日双语", Some("zh-Hans"), Format::Ass), ("e3", "jpn", Some("jpn"), Format::Vtt)]
        );

        let (ass, format) = load(&cache, 1, &video, "e2").await.expect("ass");
        assert_eq!(format, Format::Ass);
        assert!(ass.starts_with("[Script Info]"), "{ass}");
        assert!(
            ass.contains("Dialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,第一句，带逗号\nDialogue: 0,0:00:09.80,0:00:10.80,Default,,0,0,0,,第二句\n"),
            "{ass}"
        );
        let (vtt, format) = load(&cache, 1, &video, "e3").await.expect("vtt");
        assert_eq!(format, Format::Vtt);
        assert_eq!(
            vtt,
            "WEBVTT\n\n00:00:01.500 --> 00:00:06.500\nこんにちは\n\n00:00:10.500 --> 00:00:15.500\nさようなら\n\n"
        );
        assert!(matches!(load(&cache, 1, &video, "e4").await, Err(AppError::NotFound)), "图形字幕轨不提供");

        assert_eq!(attachments(&cache, 1, &video).await.expect("fonts"), vec!["FZLanTing.ttf".to_owned()]);
        let font = attachment_path(&cache, 1, &video, "FZLanTing.ttf").expect("path");
        assert_eq!(std::fs::read(font).expect("r"), b"FONTDATA");
    }

    #[tokio::test]
    async fn non_mkv_has_only_external_subtitles() {
        let tmp = tempfile::tempdir().expect("tmp");
        let video = tmp.path().join("a.mp4");
        std::fs::write(&video, b"\x00\x00\x00\x18ftypmp42").expect("w");
        std::fs::write(tmp.path().join("a.zh.srt"), b"1\n00:00:01,000 --> 00:00:02,000\nhi\n").expect("w");
        let tracks = list(&video).await.expect("list");
        assert_eq!(tracks.len(), 1);
        assert!(!tracks[0].embedded);
        assert!(attachments(tmp.path(), 1, &video).await.expect("fonts").is_empty());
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
    fn rejects_font_paths_outside_cache() {
        let tmp = tempfile::tempdir().expect("tmp");
        let v = tmp.path().join("a.mkv");
        assert!(attachment_path(tmp.path(), 1, &v, "../x.ttf").is_none());
        assert!(attachment_path(tmp.path(), 1, &v, "a.exe").is_none());
    }
}
