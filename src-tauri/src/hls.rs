//! MKV 实时转封装成 HLS（fMP4 分片），给播不了 MKV 的 WebKit（macOS 桌面版、Safari）用。
//!
//! 不解码、不重新编码：音视频帧原样搬进 fMP4。分片按 Cues 里的视频关键帧切，每片约 4–10 秒：
//! 第 n 片就是文件里从第 n 个分界关键帧的数据块到下一个分界关键帧的数据块之间的全部数据块，
//! 所以每一帧恰好落在一片里，拖动进度时每片都能单独生成，不用先扫完整个文件。
//!
//! - 视频：H.264（avc1）、HEVC（hvc1，参数集要在 CodecPrivate 里）、AV1
//! - 音频：AAC、FLAC、Opus、AC-3、E-AC-3（杜比的两种 WebKit 都能解）；选默认音轨，默认音轨不支持时选第一条支持的
//! - WebKit 解不了的音轨（DTS、TrueHD、MP3 等）：有 ffmpeg 时只把音频转成 AAC（见 [`crate::audio_transcode`]），视频照搬
//! - 不支持的（没有 ffmpeg 时的上述音轨、没有 Cues 的文件等）返回 [`Error::Unsupported`]，播放页转到 mpv
//!
//! MKV 只存显示时间。解码时间取本片显示时间排序后的序列，显示时间偏移可为负（trun 版本 1），
//! 这样不必知道编码器的帧重排深度，相邻分片的解码时间也是连续的。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use crate::audio_transcode::{self, Transcoder};
use crate::fmp4::{self, SampleEntry, TrackFragment, TrackInit};
use crate::mkv::{self, MediaKind, MediaTrack};

/// 分片目标长度：从上一个分界起至少这么长才在下一个关键帧处分界
const TARGET_SEGMENT_NS: i64 = 4_000_000_000;
const VIDEO_ID: u32 = 1;
const AUDIO_ID: u32 = 2;

#[derive(Debug)]
pub enum Error {
    /// 编码或文件结构不支持转封装，原因用于日志
    Unsupported(String),
    NotFound,
    /// 暂时给不出（音频转码正被别的请求改到别处），客户端稍后重试
    Retry,
    Io(std::io::Error),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

type Result<T> = std::result::Result<T, Error>;

fn unsupported(msg: impl Into<String>) -> Error {
    Error::Unsupported(msg.into())
}

/// 给谁播：决定哪些音轨能原样搬运
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// WebKit 原生 HLS：AAC、FLAC、Opus、AC-3、E-AC-3 原样搬运
    Native,
    /// Chromium 上的 hls.js（MSE）：解不了杜比，AC-3 / E-AC-3 也转成 AAC
    Mse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioCodec {
    Aac,
    Flac,
    Opus,
    Ac3,
    Eac3,
}

/// 一部片子的转封装计划：轨道、分片边界。按文件缓存
struct Plan {
    info: mkv::Info,
    video: MediaTrack,
    audio: Option<(MediaTrack, AudioCodec)>,
    /// 音轨不能原样搬运、改由 ffmpeg 转成 AAC 时的转码器（这时 `audio` 为空）
    transcode: Option<Transcoder>,
    init: Vec<TrackInit>,
    video_timescale: u32,
    audio_timescale: u32,
    /// 每帧时长（视频时间刻度），本片最后一帧用
    frame_duration: u32,
    /// 分片：开始时间与所在簇
    segments: Vec<Boundary>,
    duration_ns: i64,
    /// 已经找到的分界数据块位置（第 n 个分界）
    resolved: Mutex<HashMap<usize, u64>>,
}

#[derive(Debug, Clone, Copy)]
struct Boundary {
    time_ns: i64,
    cluster: u64,
}

type Key = (PathBuf, u64, Option<SystemTime>, Target);

/// 最近用过的几部片子的计划：播放时每个分片请求都要用
type PlanCache = Mutex<Vec<(Key, Arc<Plan>)>>;
static PLANS: LazyLock<PlanCache> = LazyLock::new(|| Mutex::new(Vec::new()));
const PLAN_CACHE: usize = 4;

fn plan(path: &Path, target: Target) -> Result<Arc<Plan>> {
    let meta = std::fs::metadata(path).map_err(|_| Error::NotFound)?;
    let key: Key = (path.to_path_buf(), meta.len(), meta.modified().ok(), target);
    {
        let cache = PLANS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, p)) = cache.iter().find(|(k, _)| *k == key) {
            return Ok(p.clone());
        }
    }
    let p = Arc::new(build_plan(path, target)?);
    let mut cache = PLANS.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|(k, _)| (&k.0, k.3) != (&key.0, key.3));
    cache.insert(0, (key, p.clone()));
    cache.truncate(PLAN_CACHE);
    Ok(p)
}

/// 主音轨排最前：默认音轨，没有标默认的取第一条
fn sorted_audios(info: &mkv::Info) -> Vec<&MediaTrack> {
    let mut audios: Vec<&MediaTrack> = info.media.iter().filter(|t| t.kind == MediaKind::Audio && t.enabled).collect();
    audios.sort_by_key(|t| !t.default);
    audios
}

/// 主音轨的 Matroska CodecID（如 `A_EAC3`）；不是 MKV 或没有音轨时为空。
/// 播放页据此判断浏览器直接读原文件时有没有声音
pub fn main_audio_codec(path: &Path) -> Result<Option<String>> {
    let Some(info) = mkv::probe(path)? else {
        return Ok(None);
    };
    Ok(sorted_audios(&info).first().map(|t| t.codec_id.clone()))
}

fn build_plan(path: &Path, target: Target) -> Result<Plan> {
    let info = mkv::probe(path)?.ok_or_else(|| unsupported("不是 Matroska 文件"))?;
    let video = info
        .media
        .iter()
        .find(|t| t.kind == MediaKind::Video && t.enabled)
        .cloned()
        .ok_or_else(|| unsupported("没有视频轨"))?;
    if !video.decodable() {
        return Err(unsupported("视频轨数据有加密或不支持的压缩"));
    }
    let video_entry = video_entry(&video)?;

    // 音轨：优先默认音轨（没有标默认的取第一条）。它转不了时只换同语言的音轨，
    // 不换成评论音轨、配音等别的语言，那种情况交给 mpv 播主音轨；主音轨没标语言时无从判断，也不换
    let audios = sorted_audios(&info);
    let main_language = audios.first().and_then(|t| t.language.clone());
    let mut audio = None;
    let mut reasons = Vec::new();
    for (i, t) in audios.iter().enumerate() {
        if i > 0 && (main_language.is_none() || t.language != main_language) {
            continue;
        }
        match audio_entry(t, || mkv::first_frame(path, &info, t)) {
            Ok((AudioCodec::Ac3 | AudioCodec::Eac3, ..)) if target == Target::Mse => reasons.push(format!("{} 在这个浏览器里解不了", t.codec_id)),
            Ok((codec, entry, timescale)) if t.decodable() => {
                audio = Some(((*t).clone(), codec, entry, timescale));
                break;
            }
            Ok(_) => reasons.push(format!("音轨 {} 数据不可解", t.number)),
            Err(Error::Unsupported(r)) => reasons.push(r),
            Err(e) => return Err(e),
        }
    }
    // 没有能原样搬运的音轨：有 ffmpeg 就把主音轨转成 AAC
    let mut transcode = None;
    if audio.is_none()
        && let Some(main) = audios.first()
    {
        let Some(ffmpeg) = audio_transcode::ffmpeg() else {
            return Err(unsupported(format!("没有能转封装的音轨，也没有 ffmpeg 可以转码：{}", reasons.join("；"))));
        };
        // ffmpeg 按文件里的顺序给音轨编号
        let index = info
            .media
            .iter()
            .filter(|t| t.kind == MediaKind::Audio)
            .position(|t| t.number == main.number)
            .unwrap_or(0);
        let output = audio_transcode::Output::for_source(main.sample_rate, main.channels);
        tracing::info!(codec = %main.codec_id, channels = output.channels, "音轨用 ffmpeg 转成 AAC");
        transcode = Some(Transcoder::new(ffmpeg, path, index, output));
    }

    let scale = info.timestamp_scale();
    // 时间戳单位整除 1 秒（通常是 1 毫秒）时直接用它作视频时间刻度，换算没有误差
    let video_timescale = match 1_000_000_000u64.checked_div(scale) {
        Some(ts) if 1_000_000_000 % scale == 0 && (1000..=1_000_000).contains(&ts) => ts as u32,
        _ => 90_000,
    };
    let frame_ns = video.default_duration_ns.unwrap_or(41_708_333);
    let frame_duration = to_units(frame_ns as i64, video_timescale).max(1) as u32;

    let cues = mkv::read_cues(path, &info)?;
    let mut points: Vec<(i64, u64)> = cues.iter().filter(|c| c.track == video.number).map(|c| (c.time_ns, c.cluster)).collect();
    points.sort();
    points.dedup_by_key(|p| p.0);
    let duration_ns = info.duration_ns.ok_or_else(|| unsupported("没有片长"))?;
    let first = info.first_cluster.ok_or_else(|| unsupported("没有数据簇"))?;
    if points.is_empty() {
        return Err(unsupported("没有 Cues 索引（可能还没下载完）"));
    }
    // 第一片从第一个关键帧的时间算起：文件不从 0 开始时（如从 TS 剪出来的），0 到它之间没有视频，不能单独成片
    let mut segments = vec![Boundary {
        time_ns: points[0].0.max(0),
        cluster: first,
    }];
    for (t, cluster) in points {
        let last = segments.last().map_or(0, |b| b.time_ns);
        // 离片尾太近的不再分界，免得最后一片只有零点几秒
        if t - last >= TARGET_SEGMENT_NS && duration_ns - t >= 1_000_000_000 {
            segments.push(Boundary { time_ns: t, cluster });
        }
    }

    let mut init = vec![TrackInit {
        id: VIDEO_ID,
        timescale: video_timescale,
        entry: video_entry,
    }];
    let (audio, audio_timescale) = match audio {
        Some((t, codec, entry, timescale)) => {
            init.push(TrackInit {
                id: AUDIO_ID,
                timescale,
                entry,
            });
            (Some((t, codec)), timescale)
        }
        None => match &transcode {
            Some(t) => {
                let out = t.output();
                init.push(TrackInit {
                    id: AUDIO_ID,
                    timescale: out.sample_rate,
                    entry: SampleEntry::Audio {
                        fourcc: *b"mp4a",
                        channels: out.channels,
                        sample_rate: out.sample_rate,
                        config: fmp4::esds(&out.asc()),
                    },
                });
                (None, out.sample_rate)
            }
            None => (None, 0),
        },
    };
    Ok(Plan {
        info,
        video,
        audio,
        transcode,
        init,
        video_timescale,
        audio_timescale,
        frame_duration,
        segments,
        duration_ns,
        resolved: Mutex::new(HashMap::new()),
    })
}

fn to_units(ns: i64, timescale: u32) -> i64 {
    (i128::from(ns) * i128::from(timescale) / 1_000_000_000) as i64
}

fn video_entry(t: &MediaTrack) -> Result<SampleEntry> {
    let p = &t.private;
    let fourcc = match t.codec_id.as_str() {
        "V_MPEG4/ISO/AVC" if p.len() >= 7 => *b"avc1",
        // hvc1 要求参数集都在 hvcC 里；hev1（参数集在码流里）WebKit 不认
        "V_MPEGH/ISO/HEVC" if p.len() >= 23 && p[22] > 0 => *b"hvc1",
        "V_AV1" if p.len() >= 4 => *b"av01",
        other => return Err(unsupported(format!("视频编码 {other} 不支持"))),
    };
    let dim = |v: u64| u16::try_from(v).unwrap_or(u16::MAX);
    Ok(SampleEntry::Video {
        fourcc,
        width: dim(t.width),
        height: dim(t.height),
        config: p.clone(),
    })
}

/// 音轨的样本描述：（编码, 样本描述, 时间刻度）
/// `first_frame` 读出这条轨的第一帧：AC-3 / E-AC-3 没有 CodecPrivate，参数在帧头里
fn audio_entry(t: &MediaTrack, first_frame: impl FnOnce() -> std::io::Result<Option<Vec<u8>>>) -> Result<(AudioCodec, SampleEntry, u32)> {
    let channels = u16::try_from(t.channels).unwrap_or(2);
    match t.codec_id.as_str() {
        id if id == "A_AAC" || id.starts_with("A_AAC/") => {
            let asc = if t.private.len() >= 2 { t.private.clone() } else { legacy_asc(id, t)? };
            let rate = asc_rate(&asc).unwrap_or(t.sample_rate as u32);
            if rate == 0 {
                return Err(unsupported("AAC 采样率未知"));
            }
            Ok((
                AudioCodec::Aac,
                SampleEntry::Audio {
                    fourcc: *b"mp4a",
                    channels,
                    sample_rate: rate,
                    config: fmp4::esds(&asc),
                },
                rate,
            ))
        }
        "A_FLAC" => {
            let (dfla, rate, ch) = flac_config(&t.private).ok_or_else(|| unsupported("FLAC 头信息不对"))?;
            Ok((
                AudioCodec::Flac,
                SampleEntry::Audio {
                    fourcc: *b"fLaC",
                    channels: ch,
                    sample_rate: rate,
                    config: dfla,
                },
                rate,
            ))
        }
        "A_OPUS" => {
            let (dops, ch) = opus_config(&t.private).ok_or_else(|| unsupported("Opus 头信息不对"))?;
            Ok((
                AudioCodec::Opus,
                SampleEntry::Audio {
                    fourcc: *b"Opus",
                    channels: ch,
                    sample_rate: 48_000,
                    config: dops,
                },
                48_000,
            ))
        }
        "A_AC3" | "A_EAC3" => {
            if !t.decodable() {
                return Err(unsupported("杜比音轨数据不可解"));
            }
            let frame = first_frame()?.ok_or_else(|| unsupported("杜比音轨开头没有数据"))?;
            let d = dolby_config(&frame).ok_or_else(|| unsupported("AC-3 / E-AC-3 帧头不对"))?;
            Ok((
                if d.enhanced { AudioCodec::Eac3 } else { AudioCodec::Ac3 },
                SampleEntry::Audio {
                    fourcc: if d.enhanced { *b"ec-3" } else { *b"ac-3" },
                    channels: d.channels,
                    sample_rate: d.sample_rate,
                    config: d.config,
                },
                d.sample_rate,
            ))
        }
        other => Err(unsupported(format!("音频编码 {other} 不支持"))),
    }
}

/// 按位读（高位在前）
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn get(&mut self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = *self.data.get(self.pos / 8)?;
            v = (v << 1) | u32::from((byte >> (7 - self.pos % 8)) & 1);
            self.pos += 1;
        }
        Some(v)
    }
}

/// 按位写（高位在前），末尾补 0 到整字节
#[derive(Default)]
struct BitWriter {
    out: Vec<u8>,
    used: usize,
}

impl BitWriter {
    fn put(&mut self, n: usize, v: u32) {
        for i in (0..n).rev() {
            if self.used.is_multiple_of(8) {
                self.out.push(0);
            }
            if let Some(last) = self.out.last_mut() {
                *last |= (((v >> i) & 1) as u8) << (7 - self.used % 8);
            }
            self.used += 1;
        }
    }
}

const AC3_RATES: [u32; 3] = [48_000, 44_100, 32_000];
/// AC-3 各码率档（frmsizecod / 2）的码率，kbit/s
const AC3_BITRATES: [u32; 19] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640];
/// acmod 对应的主声道数（不含低音）
const AC3_CHANNELS: [u16; 8] = [2, 1, 2, 3, 3, 4, 4, 5];

/// 一个 E-AC-3 同步帧的帧头
struct Eac3Frame {
    /// 0 独立子流，1 依赖子流，2 独立子流（内含 AC-3 转换而来的数据）
    stream_type: u32,
    substream: u32,
    /// 整帧字节数
    size: usize,
    fscod: u32,
    /// 这一帧的音频块数（每块 256 个采样）
    blocks: u32,
    acmod: u32,
    lfe: u32,
    bsid: u32,
    /// 依赖子流的声道位置表（没有时为空）
    chanmap: Option<u32>,
}

fn eac3_frame(d: &[u8]) -> Option<Eac3Frame> {
    let mut b = Bits { data: d, pos: 0 };
    if b.get(16)? != 0x0B77 {
        return None;
    }
    let stream_type = b.get(2)?;
    let substream = b.get(3)?;
    let size = (b.get(11)? as usize + 1) * 2;
    let fscod = b.get(2)?;
    // fscod 3 是减半采样率（24 kHz 以下），番剧里见不到，不支持
    if fscod == 3 || stream_type == 3 {
        return None;
    }
    let blocks = [1, 2, 3, 6][b.get(2)? as usize];
    let acmod = b.get(3)?;
    let lfe = b.get(1)?;
    let bsid = b.get(5)?;
    if !(11..=16).contains(&bsid) {
        return None;
    }
    b.get(5)?; // dialnorm
    if b.get(1)? == 1 {
        b.get(8)?; // compr
    }
    if acmod == 0 {
        b.get(5)?;
        if b.get(1)? == 1 {
            b.get(8)?;
        }
    }
    let chanmap = if stream_type == 1 && b.get(1)? == 1 { Some(b.get(16)?) } else { None };
    Some(Eac3Frame {
        stream_type,
        substream,
        size,
        fscod,
        blocks,
        acmod,
        lfe,
        bsid,
        chanmap,
    })
}

/// 一个 MKV 帧里的各个 E-AC-3 同步帧（独立子流和跟在后面的依赖子流）
fn eac3_frames(mut d: &[u8]) -> Vec<Eac3Frame> {
    let mut out = Vec::new();
    // 上限只为防畸形数据：正常是 1 个独立子流加至多几个依赖子流
    while out.len() < 64 {
        let Some(f) = eac3_frame(d) else { break };
        let Some(rest) = d.get(f.size..) else { break };
        d = rest;
        out.push(f);
    }
    out
}

struct DolbyConfig {
    enhanced: bool,
    sample_rate: u32,
    channels: u16,
    /// `dac3` 或 `dec3` 盒子
    config: Vec<u8>,
}

/// 从第一帧读出 AC-3 / E-AC-3 的参数，生成样本描述里的 `dac3` / `dec3`（ETSI TS 102 366 附录 F）
fn dolby_config(frame: &[u8]) -> Option<DolbyConfig> {
    let mut b = Bits { data: frame, pos: 0 };
    if b.get(16)? != 0x0B77 {
        return None;
    }
    // bsid 在两种帧头里位置相同（第 40 位起 5 位）：10 以下是 AC-3，11–16 是 E-AC-3
    b.pos = 40;
    let bsid = b.get(5)?;
    if bsid <= 10 {
        b.pos = 32;
        let fscod = b.get(2)?;
        let rate_code = b.get(6)? >> 1;
        b.get(5)?;
        let bsmod = b.get(3)?;
        let acmod = b.get(3)?;
        if acmod & 1 != 0 && acmod != 1 {
            b.get(2)?; // cmixlev
        }
        if acmod & 4 != 0 {
            b.get(2)?; // surmixlev
        }
        if acmod == 2 {
            b.get(2)?; // dsurmod
        }
        let lfe = b.get(1)?;
        let sample_rate = *AC3_RATES.get(fscod as usize)?;
        AC3_BITRATES.get(rate_code as usize)?;
        let mut w = BitWriter::default();
        w.put(2, fscod);
        w.put(5, bsid);
        w.put(3, bsmod);
        w.put(3, acmod);
        w.put(1, lfe);
        w.put(5, rate_code);
        w.put(5, 0);
        return Some(DolbyConfig {
            enhanced: false,
            sample_rate,
            channels: AC3_CHANNELS[acmod as usize] + lfe as u16,
            config: fmp4::boxed(b"dac3", &w.out),
        });
    }

    let frames = eac3_frames(frame);
    let first = frames.first()?;
    if first.stream_type == 1 {
        return None; // 必须以独立子流开头
    }
    let sample_rate = *AC3_RATES.get(first.fscod as usize)?;
    let samples: u32 = frames.iter().filter(|f| f.stream_type != 1 && f.substream == 0).map(|f| f.blocks * 256).sum();
    let bytes: usize = frames.iter().map(|f| f.size).sum();
    let kbps = (bytes as u64 * 8 * u64::from(sample_rate) / u64::from(samples.max(1)) / 1000).min(0x1FFF) as u32;

    // 独立子流各一项，后面跟着的依赖子流记在它名下
    struct Sub<'a> {
        head: &'a Eac3Frame,
        deps: u32,
        chan_loc: u32,
    }
    let mut subs: Vec<Sub> = Vec::new();
    for f in &frames {
        if f.stream_type != 1 {
            // 同一个子流在一帧里出现多次（每个同步帧不足 6 块时）只记一次
            if subs.iter().all(|s| s.head.substream != f.substream) {
                subs.push(Sub { head: f, deps: 0, chan_loc: 0 });
            }
        } else if let Some(s) = subs.last_mut() {
            s.deps += 1;
            // 与 FFmpeg（movenc.c 的 handle_eac3）取法一致
            s.chan_loc |= f.chanmap.map_or(f.acmod, |m| (m >> 5) & 0x1F);
        }
    }
    if subs.len() > 8 {
        return None;
    }
    let mut w = BitWriter::default();
    w.put(13, kbps);
    w.put(3, subs.len() as u32 - 1);
    for s in &subs {
        w.put(2, s.head.fscod);
        w.put(5, s.head.bsid);
        w.put(2, 0); // 保留位、asvc
        w.put(3, 0); // bsmod：在帧头深处，按“完整主声道”写
        w.put(3, s.head.acmod);
        w.put(1, s.head.lfe);
        w.put(3, 0);
        w.put(4, s.deps.min(15));
        if s.deps > 0 {
            w.put(9, s.chan_loc);
        } else {
            w.put(1, 0);
        }
    }
    Some(DolbyConfig {
        enhanced: true,
        sample_rate,
        channels: AC3_CHANNELS[first.acmod as usize] + first.lfe as u16,
        config: fmp4::boxed(b"dec3", &w.out),
    })
}

const AAC_RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];

/// AudioSpecificConfig 里的采样率
fn asc_rate(asc: &[u8]) -> Option<u32> {
    let bits = u32::from_be_bytes([*asc.first()?, *asc.get(1)?, asc.get(2).copied().unwrap_or(0), asc.get(3).copied().unwrap_or(0)]);
    let mut pos = 5;
    if bits >> 27 == 31 {
        pos += 6; // 扩展的对象类型
    }
    let index = (bits >> (32 - pos - 4)) & 0xF;
    if index == 15 {
        let b = asc.get(..5)?;
        let wide = u64::from_be_bytes([0, 0, 0, b[0], b[1], b[2], b[3], b[4]]);
        let start = 40 - (pos + 4) - 24;
        return Some(((wide >> start) & 0xFF_FFFF) as u32);
    }
    AAC_RATES.get(index as usize).copied()
}

/// 旧写法的 CodecID（`A_AAC/MPEG4/LC` 等）没有 CodecPrivate：按 LC 生成 AudioSpecificConfig
fn legacy_asc(id: &str, t: &MediaTrack) -> Result<Vec<u8>> {
    if id.contains("SBR") {
        return Err(unsupported("旧式 HE-AAC 不支持"));
    }
    let index = AAC_RATES
        .iter()
        .position(|r| f64::from(*r) == t.sample_rate)
        .ok_or_else(|| unsupported("AAC 采样率不标准"))? as u16;
    let ch = u16::try_from(t.channels.min(7)).unwrap_or(2);
    let v: u16 = (2 << 11) | (index << 7) | (ch << 3);
    Ok(v.to_be_bytes().to_vec())
}

/// FLAC 的 CodecPrivate（`fLaC` + 元数据块）转成 `dfLa`：只留 STREAMINFO。返回（dfLa, 采样率, 声道数）
fn flac_config(private: &[u8]) -> Option<(Vec<u8>, u32, u16)> {
    let body = private.strip_prefix(b"fLaC")?;
    let (head, rest) = body.split_at_checked(4)?;
    if head[0] & 0x7F != 0 {
        return None; // 第一个块必须是 STREAMINFO
    }
    let len = usize::from(head[1]) << 16 | usize::from(head[2]) << 8 | usize::from(head[3]);
    let info = rest.get(..len)?;
    if info.len() < 18 {
        return None;
    }
    let rate = (u32::from(info[10]) << 12) | (u32::from(info[11]) << 4) | (u32::from(info[12]) >> 4);
    let channels = u16::from((info[12] >> 1) & 0x07) + 1;
    let mut block = vec![0x80, head[1], head[2], head[3]]; // 最后一个块
    block.extend_from_slice(info);
    Some((fmp4::full(b"dfLa", 0, 0, &block), rate, channels))
}

/// OpusHead（小端）转成 `dOps`（大端）。返回（dOps, 声道数）
fn opus_config(head: &[u8]) -> Option<(Vec<u8>, u16)> {
    if head.len() < 19 || !head.starts_with(b"OpusHead") {
        return None;
    }
    let channels = head[9];
    let mut d = vec![0, channels];
    d.extend_from_slice(&u16::from_le_bytes([head[10], head[11]]).to_be_bytes());
    d.extend_from_slice(&u32::from_le_bytes([head[12], head[13], head[14], head[15]]).to_be_bytes());
    d.extend_from_slice(&i16::from_le_bytes([head[16], head[17]]).to_be_bytes());
    let family = head[18];
    d.push(family);
    if family != 0 {
        let table = head.get(19..21 + usize::from(channels))?;
        d.extend_from_slice(table);
    }
    Some((fmp4::boxed(b"dOps", &d), u16::from(channels)))
}

/// 一帧音频的采样数；解不出时返回 None
fn audio_frame_samples(codec: AudioCodec, data: &[u8]) -> Option<u32> {
    match codec {
        AudioCodec::Aac => Some(1024),
        AudioCodec::Opus => {
            let toc = *data.first()?;
            let config = toc >> 3;
            // 每帧采样数（48 kHz）：SILK 10/20/40/60 ms，混合 10/20 ms，CELT 2.5/5/10/20 ms
            let per_frame: u32 = match config {
                0..=11 => [480, 960, 1920, 2880][usize::from(config % 4)],
                12..=15 => [480, 960][usize::from(config % 2)],
                _ => [120, 240, 480, 960][usize::from(config % 4)],
            };
            let count = match toc & 0x03 {
                0 => 1,
                1 | 2 => 2,
                _ => u32::from(*data.get(1)? & 0x3F),
            };
            Some(per_frame * count)
        }
        AudioCodec::Flac => flac_block_size(data),
        // AC-3 同步帧固定 6 块 × 256
        AudioCodec::Ac3 => Some(1536),
        AudioCodec::Eac3 => {
            let n: u32 = eac3_frames(data)
                .iter()
                .filter(|f| f.stream_type != 1 && f.substream == 0)
                .map(|f| f.blocks * 256)
                .sum();
            (n > 0).then_some(n)
        }
    }
}

/// FLAC 帧头里的块大小
fn flac_block_size(d: &[u8]) -> Option<u32> {
    if d.len() < 5 || d[0] != 0xFF || d[1] & 0xFE != 0xF8 {
        return None;
    }
    let code = d[2] >> 4;
    match code {
        1 => Some(192),
        2..=5 => Some(576 << (code - 2)),
        8..=15 => Some(256 << (code - 8)),
        6 | 7 => {
            // 块大小写在帧头末尾，前面是 UTF-8 编码的帧号（1–7 字节）
            let lead = d[4];
            let n = if lead < 0x80 { 1 } else { lead.leading_ones() as usize };
            let at = 4 + n;
            if code == 6 {
                Some(u32::from(*d.get(at)?) + 1)
            } else {
                Some(u32::from(u16::from_be_bytes([*d.get(at)?, *d.get(at + 1)?])) + 1)
            }
        }
        _ => None,
    }
}

/// HLS 媒体播放列表
pub fn playlist(path: &Path, target: Target) -> Result<String> {
    let p = plan(path, target)?;
    let mut lengths = Vec::with_capacity(p.segments.len());
    for (i, b) in p.segments.iter().enumerate() {
        let end = p.segments.get(i + 1).map_or(p.duration_ns, |n| n.time_ns);
        lengths.push((end - b.time_ns).max(1) as f64 / 1e9);
    }
    let target = lengths.iter().copied().fold(1.0f64, f64::max).ceil() as u64;
    let mut out = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-MAP:URI=\"init.mp4\"\n"
    );
    for (i, len) in lengths.iter().enumerate() {
        out.push_str(&format!("#EXTINF:{len:.6},\n{i}.m4s\n"));
    }
    out.push_str("#EXT-X-ENDLIST\n");
    Ok(out)
}

/// 初始化段
pub fn init(path: &Path, target: Target) -> Result<Vec<u8>> {
    let p = plan(path, target)?;
    Ok(fmp4::init_segment(&p.init))
}

/// 第 n 个分界的数据块位置
fn boundary_pos(path: &Path, p: &Plan, n: usize) -> Result<u64> {
    let b = p.segments[n];
    if n == 0 {
        return Ok(b.cluster);
    }
    if let Some(pos) = p.resolved.lock().unwrap_or_else(|e| e.into_inner()).get(&n) {
        return Ok(*pos);
    }
    // 找不到对应的数据块（Cues 与数据不符）时退回到簇的开头
    let pos = mkv::find_block(path, &p.info, b.cluster, p.video.number, b.time_ns)?.unwrap_or(b.cluster);
    p.resolved.lock().unwrap_or_else(|e| e.into_inner()).insert(n, pos);
    Ok(pos)
}

/// 第 n 个媒体段
pub fn segment(path: &Path, n: usize, target: Target) -> Result<Vec<u8>> {
    let p = plan(path, target)?;
    if n >= p.segments.len() {
        return Err(Error::NotFound);
    }
    let from = boundary_pos(path, &p, n)?;
    let to = if n + 1 < p.segments.len() {
        Some(boundary_pos(path, &p, n + 1)?)
    } else {
        None
    };
    let mut tracks = vec![&p.video];
    if let Some((a, _)) = &p.audio {
        tracks.push(a);
    }
    let frames = mkv::read_frames(path, &p.info, p.segments[n].cluster, from, to, &tracks)?;

    let mut video = Vec::new();
    let mut audio = Vec::new();
    for f in frames {
        if f.track == p.video.number {
            video.push(f);
        } else {
            audio.push(f);
        }
    }
    if video.is_empty() {
        return Err(Error::NotFound);
    }
    let mut out = vec![video_fragment(&p, video)];
    if let Some((_, codec)) = p.audio
        && !audio.is_empty()
    {
        out.push(audio_fragment(&p, codec, audio));
    }
    if let Some(t) = &p.transcode {
        // 转码输出的第 j 帧从源音轨的第 j × 1024 个采样开始：分片要的是起点落在本片时间范围里的那些帧
        let frame_at = |ns: i64| (to_units(ns.max(0), p.audio_timescale) as u64).div_ceil(audio_transcode::FRAME_SAMPLES);
        let first = frame_at(p.segments[n].time_ns);
        let end = p.segments.get(n + 1).map(|b| frame_at(b.time_ns));
        let frames = t.frames(first, end).map_err(|e| match e {
            audio_transcode::Error::Retry => Error::Retry,
            audio_transcode::Error::Failed(msg) => Error::Io(std::io::Error::other(msg)),
        })?;
        if !frames.is_empty() {
            out.push(TrackFragment {
                id: AUDIO_ID,
                video: false,
                base_time: first * audio_transcode::FRAME_SAMPLES,
                samples: frames
                    .into_iter()
                    .map(|data| fmp4::Sample {
                        duration: audio_transcode::FRAME_SAMPLES as u32,
                        keyframe: true,
                        cts: 0,
                        data,
                    })
                    .collect(),
            });
        }
    }
    Ok(fmp4::media_segment(u32::try_from(n + 1).unwrap_or(u32::MAX), &out))
}

fn video_fragment(p: &Plan, frames: Vec<mkv::Frame>) -> TrackFragment {
    let mut pts: Vec<i64> = frames.iter().map(|f| to_units(f.block_ns, p.video_timescale)).collect();
    // 解码时间：本片显示时间排序后依次分给各帧
    let mut dts = pts.clone();
    dts.sort_unstable();
    // 片头的帧可能有负时间戳（解码时间不能为负）：整片一起往后挪，不把它们压成同一个 0
    let shift = (-dts[0]).max(0);
    for t in pts.iter_mut().chain(dts.iter_mut()) {
        *t += shift;
    }
    // 本片最后一帧的时长：取本片帧间隔的中位数，没有时用 DefaultDuration
    let mut gaps: Vec<i64> = dts.windows(2).map(|w| w[1] - w[0]).filter(|g| *g > 0).collect();
    gaps.sort_unstable();
    let last = gaps.get(gaps.len() / 2).copied().unwrap_or(i64::from(p.frame_duration));
    let samples = frames
        .into_iter()
        .enumerate()
        .map(|(i, f)| {
            let duration = dts.get(i + 1).map_or(last, |next| next - dts[i]);
            fmp4::Sample {
                duration: u32::try_from(duration.max(0)).unwrap_or(0),
                keyframe: f.keyframe,
                cts: i32::try_from(pts[i] - dts[i]).unwrap_or(0),
                data: f.data,
            }
        })
        .collect();
    TrackFragment {
        id: VIDEO_ID,
        video: true,
        base_time: u64::try_from(dts[0]).unwrap_or(0),
        samples,
    }
}

fn audio_fragment(p: &Plan, codec: AudioCodec, frames: Vec<mkv::Frame>) -> TrackFragment {
    let ts = p.audio_timescale;
    let block_units = |f: &mkv::Frame| to_units(f.block_ns, ts).max(0);
    // 每帧时长按编码算；解不出时用与下一块的时间差
    let mut durations: Vec<Option<u32>> = frames.iter().map(|f| audio_frame_samples(codec, &f.data)).collect();
    for i in 0..frames.len() {
        if durations[i].is_none() {
            let gap = frames.get(i + 1).map(|n| block_units(n) - block_units(&frames[i])).filter(|g| *g > 0);
            durations[i] = Some(gap.map_or(1024, |g| u32::try_from(g).unwrap_or(1024)));
        }
    }
    // 分片从完整的块开始，第一帧就是块的第一帧；之后的帧按时长顺排
    let base = block_units(&frames[0]);
    let samples = frames
        .into_iter()
        .zip(durations)
        .map(|(f, d)| fmp4::Sample {
            duration: d.unwrap_or(1024),
            keyframe: true,
            cts: 0,
            data: f.data,
        })
        .collect();
    TrackFragment {
        id: AUDIO_ID,
        video: false,
        base_time: u64::try_from(base).unwrap_or(0),
        samples,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aac_sample_rate() {
        assert_eq!(asc_rate(&[0x11, 0x90]), Some(48000)); // LC 48k 立体声
        assert_eq!(asc_rate(&[0x12, 0x10]), Some(44100));
        // HE-AAC（SBR）：核心 24k
        assert_eq!(asc_rate(&[0x13, 0x10, 0x56, 0xE5, 0x98]), Some(24000));
    }

    #[test]
    fn opus_frame_sizes() {
        // config 31（CELT 20 ms）、单帧
        assert_eq!(audio_frame_samples(AudioCodec::Opus, &[31 << 3]), Some(960));
        // config 15（混合 20 ms）、两帧
        assert_eq!(audio_frame_samples(AudioCodec::Opus, &[(15 << 3) | 1]), Some(1920));
        // code 3：帧数在第二个字节
        assert_eq!(audio_frame_samples(AudioCodec::Opus, &[(1 << 3) | 3, 3]), Some(2880));
    }

    #[test]
    fn flac_block_sizes() {
        assert_eq!(flac_block_size(&[0xFF, 0xF8, 0xC9, 0x18, 0x00]), Some(4096));
        // 块大小码 7：16 位写在帧号之后
        assert_eq!(flac_block_size(&[0xFF, 0xF8, 0x79, 0x18, 0x05, 0x0F, 0xFF]), Some(4096));
    }

    /// 帧头取自 ffmpeg 编出的 5.1 样片，期望值是 ffmpeg 封装 MP4 时写的 dac3 / dec3
    #[test]
    fn dolby_sample_entries() {
        let ac3 = [0x0B, 0x77, 0x1A, 0xE5, 0x16, 0x40, 0xEB, 0xF8, 0x40, 0x3E];
        let d = dolby_config(&ac3).expect("dac3");
        assert!(!d.enhanced);
        assert_eq!((d.sample_rate, d.channels), (48_000, 6));
        assert_eq!(&d.config[4..], b"dac3\x10\x3D\x60");
        assert_eq!(audio_frame_samples(AudioCodec::Ac3, &ac3), Some(1536));

        let mut eac3 = vec![0x0B, 0x77, 0x01, 0xBF, 0x3F, 0x87, 0xC0, 0x00, 0x20, 0x80];
        eac3.resize(896, 0);
        let d = dolby_config(&eac3).expect("dec3");
        assert!(d.enhanced);
        assert_eq!((d.sample_rate, d.channels), (48_000, 6));
        assert_eq!(&d.config[4..], b"dec3\x07\x00\x20\x0F\x00");
        assert_eq!(audio_frame_samples(AudioCodec::Eac3, &eac3), Some(1536));
        // 帧被截断、不是同步字：解不出，不 panic
        assert_eq!(audio_frame_samples(AudioCodec::Eac3, &eac3[..100]), None);
        assert!(dolby_config(&[0x0B, 0x77, 0x01]).is_none());
        assert!(dolby_config(&[0u8; 16]).is_none());
    }

    #[test]
    fn opus_head_to_dops() {
        let mut head = b"OpusHead".to_vec();
        head.extend_from_slice(&[1, 2, 0x38, 0x01, 0x80, 0xBB, 0, 0, 0, 0, 0]);
        let (dops, ch) = opus_config(&head).expect("dOps");
        assert_eq!(ch, 2);
        assert_eq!(&dops[8..], &[0, 2, 0x01, 0x38, 0, 0, 0xBB, 0x80, 0, 0, 0]);
    }
}

/// 把一个 MKV 转出的 HLS 写到目录里，用来在 WebKit 里实测：
/// `ANINEST_TEST_MKV=<文件> ANINEST_HLS_OUT=<目录> cargo test --lib hls::dump -- --ignored --nocapture`
#[cfg(test)]
mod dump {
    #[test]
    #[ignore = "需要本机的 MKV 文件"]
    fn dump_hls() {
        let src = std::path::PathBuf::from(std::env::var("ANINEST_TEST_MKV").expect("ANINEST_TEST_MKV"));
        let out = std::path::PathBuf::from(std::env::var("ANINEST_HLS_OUT").expect("ANINEST_HLS_OUT"));
        std::fs::create_dir_all(&out).expect("mkdir");
        let started = std::time::Instant::now();
        // ANINEST_HLS_TARGET=mse：按 Chromium（hls.js）的规则，杜比音轨也转成 AAC
        let target = match std::env::var("ANINEST_HLS_TARGET").as_deref() {
            Ok("mse") => super::Target::Mse,
            _ => super::Target::Native,
        };
        let list = super::playlist(&src, target).unwrap_or_else(|e| panic!("{e:?}"));
        std::fs::write(out.join("index.m3u8"), &list).expect("w");
        std::fs::write(out.join("init.mp4"), super::init(&src, target).expect("init")).expect("w");
        let n = list.lines().filter(|l| l.ends_with(".m4s")).count();
        // ANINEST_HLS_ORDER=reverse：从后往前生成，每一片都相当于一次往回拖动（音频转码每次都要重启）
        let mut order: Vec<usize> = (0..n).collect();
        if std::env::var("ANINEST_HLS_ORDER").as_deref() == Ok("reverse") {
            order.reverse();
        }
        for i in order {
            std::fs::write(
                out.join(format!("{i}.m4s")),
                super::segment(&src, i, target).unwrap_or_else(|e| panic!("{i}: {e:?}")),
            )
            .expect("w");
        }
        println!("{n} 个分片，用时 {:?}", started.elapsed());
    }
}
