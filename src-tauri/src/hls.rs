//! MKV 实时转封装成 HLS（fMP4 分片），给播不了 MKV 的 WebKit（macOS 桌面版、Safari）用。
//!
//! 不解码、不重新编码：音视频帧原样搬进 fMP4。分片按 Cues 里的视频关键帧切，每片约 4–10 秒：
//! 第 n 片就是文件里从第 n 个分界关键帧的数据块到下一个分界关键帧的数据块之间的全部数据块，
//! 所以每一帧恰好落在一片里，拖动进度时每片都能单独生成，不用先扫完整个文件。
//!
//! - 视频：H.264（avc1）、HEVC（hvc1，参数集要在 CodecPrivate 里）、AV1
//! - 音频：AAC、FLAC、Opus；选默认音轨，默认音轨不支持时选第一条支持的
//! - 不支持的（DTS、TrueHD、AC-3、没有 Cues 的文件等）返回 [`Error::Unsupported`]，播放页转到 mpv
//!
//! MKV 只存显示时间。解码时间取本片显示时间排序后的序列，显示时间偏移可为负（trun 版本 1），
//! 这样不必知道编码器的帧重排深度，相邻分片的解码时间也是连续的。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioCodec {
    Aac,
    Flac,
    Opus,
}

/// 一部片子的转封装计划：轨道、分片边界。按文件缓存
struct Plan {
    info: mkv::Info,
    video: MediaTrack,
    audio: Option<(MediaTrack, AudioCodec)>,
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

type Key = (PathBuf, u64, Option<SystemTime>);

/// 最近用过的几部片子的计划：播放时每个分片请求都要用
type PlanCache = Mutex<Vec<(Key, Arc<Plan>)>>;
static PLANS: LazyLock<PlanCache> = LazyLock::new(|| Mutex::new(Vec::new()));
const PLAN_CACHE: usize = 4;

fn plan(path: &Path) -> Result<Arc<Plan>> {
    let meta = std::fs::metadata(path).map_err(|_| Error::NotFound)?;
    let key: Key = (path.to_path_buf(), meta.len(), meta.modified().ok());
    {
        let cache = PLANS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, p)) = cache.iter().find(|(k, _)| *k == key) {
            return Ok(p.clone());
        }
    }
    let p = Arc::new(build_plan(path)?);
    let mut cache = PLANS.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|(k, _)| k.0 != key.0);
    cache.insert(0, (key, p.clone()));
    cache.truncate(PLAN_CACHE);
    Ok(p)
}

fn build_plan(path: &Path) -> Result<Plan> {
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
    let mut audios: Vec<&MediaTrack> = info.media.iter().filter(|t| t.kind == MediaKind::Audio && t.enabled).collect();
    audios.sort_by_key(|t| !t.default);
    let main_language = audios.first().and_then(|t| t.language.clone());
    let mut audio = None;
    let mut reasons = Vec::new();
    for (i, t) in audios.iter().enumerate() {
        if i > 0 && (main_language.is_none() || t.language != main_language) {
            continue;
        }
        match audio_entry(t) {
            Ok((codec, entry, timescale)) if t.decodable() => {
                audio = Some(((*t).clone(), codec, entry, timescale));
                break;
            }
            Ok(_) => reasons.push(format!("音轨 {} 数据不可解", t.number)),
            Err(Error::Unsupported(r)) => reasons.push(r),
            Err(e) => return Err(e),
        }
    }
    if audio.is_none() && !audios.is_empty() {
        return Err(unsupported(format!("没有能转封装的音轨：{}", reasons.join("；"))));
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
    let mut segments = vec![Boundary { time_ns: 0, cluster: first }];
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
        None => (None, 0),
    };
    Ok(Plan {
        info,
        video,
        audio,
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
fn audio_entry(t: &MediaTrack) -> Result<(AudioCodec, SampleEntry, u32)> {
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
        other => Err(unsupported(format!("音频编码 {other} 不支持"))),
    }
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
pub fn playlist(path: &Path) -> Result<String> {
    let p = plan(path)?;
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
pub fn init(path: &Path) -> Result<Vec<u8>> {
    let p = plan(path)?;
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
pub fn segment(path: &Path, n: usize) -> Result<Vec<u8>> {
    let p = plan(path)?;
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
        let list = super::playlist(&src).unwrap_or_else(|e| panic!("{e:?}"));
        std::fs::write(out.join("index.m3u8"), &list).expect("w");
        std::fs::write(out.join("init.mp4"), super::init(&src).expect("init")).expect("w");
        let n = list.lines().filter(|l| l.ends_with(".m4s")).count();
        for i in 0..n {
            std::fs::write(out.join(format!("{i}.m4s")), super::segment(&src, i).unwrap_or_else(|e| panic!("{i}: {e:?}"))).expect("w");
        }
        println!("{n} 个分片，用时 {:?}", started.elapsed());
    }
}
