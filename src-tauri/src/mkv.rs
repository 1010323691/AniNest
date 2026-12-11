//! 只读的 Matroska（MKV / WebM）解析，供播放页使用：
//!
//! - 内封文字字幕与字体附件：读轨道信息、附件和簇里属于字幕轨的数据块。
//!   视频、音频数据块只读块头就跳过，不读数据，网络盘上的大文件也只需传输很少的数据。
//! - 转封装（见 [`crate::hls`]）：音视频轨参数、Cues 索引，按字节范围读出音视频帧。
//!
//! 视频文件不可信：所有要读进内存的元素都有大小上限，读到损坏或截断（下载中的文件）就停下，返回已读到的部分。
//! 参考：RFC 9559（Matroska）、RFC 8794（EBML）。

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const EBML_HEADER: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const SEEK: u32 = 0x4DBB;
const SEEK_ID: u32 = 0x53AB;
const SEEK_POSITION: u32 = 0x53AC;
const INFO: u32 = 0x1549_A966;
const TIMESTAMP_SCALE: u32 = 0x2A_D7B1;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_NUMBER: u32 = 0xD7;
const TRACK_TYPE: u32 = 0x83;
const CODEC_ID: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63A2;
const NAME: u32 = 0x536E;
const LANGUAGE: u32 = 0x22_B59C;
const LANGUAGE_BCP47: u32 = 0x22_B59D;
const FLAG_DEFAULT: u32 = 0x88;
const CONTENT_ENCODINGS: u32 = 0x6D80;
const CONTENT_ENCODING: u32 = 0x6240;
const CONTENT_ENCODING_SCOPE: u32 = 0x5032;
const CONTENT_ENCODING_TYPE: u32 = 0x5033;
const CONTENT_COMPRESSION: u32 = 0x5034;
const CONTENT_COMP_ALGO: u32 = 0x4254;
const CONTENT_COMP_SETTINGS: u32 = 0x4255;
const ATTACHMENTS: u32 = 0x1941_A469;
const ATTACHED_FILE: u32 = 0x61A7;
const FILE_NAME: u32 = 0x466E;
const FILE_MIME_TYPE: u32 = 0x4660;
const FILE_DATA: u32 = 0x465C;
const CLUSTER: u32 = 0x1F43_B675;
const CLUSTER_TIMESTAMP: u32 = 0xE7;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const BLOCK_DURATION: u32 = 0x9B;
const REFERENCE_BLOCK: u32 = 0xFB;
const DURATION: u32 = 0x4489;
const FLAG_ENABLED: u32 = 0xB9;
const DEFAULT_DURATION: u32 = 0x23_E383;
const VIDEO: u32 = 0xE0;
const PIXEL_WIDTH: u32 = 0xB0;
const PIXEL_HEIGHT: u32 = 0xBA;
const AUDIO: u32 = 0xE1;
const SAMPLING_FREQUENCY: u32 = 0xB5;
const CHANNELS: u32 = 0x9F;
const CUES: u32 = 0x1C53_BB6B;
const CUE_POINT: u32 = 0xBB;
const CUE_TIME: u32 = 0xB3;
const CUE_TRACK_POSITIONS: u32 = 0xB7;
const CUE_TRACK: u32 = 0xF7;
const CUE_CLUSTER_POSITION: u32 = 0xF1;
const CUE_RELATIVE_POSITION: u32 = 0xF0;

/// 轨道类型：视频、音频、字幕
const TRACK_TYPE_VIDEO: u64 = 1;
const TRACK_TYPE_AUDIO: u64 = 2;
const TRACK_TYPE_SUBTITLE: u64 = 0x11;
/// 一个音视频帧（解压后）的上限
pub const MAX_FRAME: u64 = 64 << 20;
/// Cues 元素的上限（两小时的片子每秒一个索引点也不到 1 MB）
const MAX_CUES: u64 = 32 << 20;
/// 读进内存的元数据元素（CodecPrivate、名称等）的上限
const MAX_META: u64 = 4 << 20;
/// 一个字幕数据块（解压后）的上限
const MAX_SUBTITLE_BLOCK: u64 = 1 << 20;
/// 一条字幕轨解出的文本总量上限
const MAX_TRACK_TEXT: usize = 64 << 20;
/// 一个附件的上限（字体包很少超过几十 MB）
pub const MAX_ATTACHMENT: u64 = 64 << 20;
/// 没写时长的字幕块：用同轨下一条的开始时间，最后一条显示这么久
const DEFAULT_DURATION_NS: i64 = 5_000_000_000;

/// 浏览器端能渲染的文字字幕编码
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextCodec {
    /// `S_TEXT/ASS`、`S_TEXT/SSA`：CodecPrivate 是文件头，数据块是去掉时间的 Dialogue 行
    Ass,
    /// `S_TEXT/UTF8`（SRT）、`S_TEXT/WEBVTT`：数据块就是字幕文本
    Plain,
}

impl TextCodec {
    fn from_codec_id(id: &str) -> Option<Self> {
        match id {
            "S_TEXT/ASS" | "S_TEXT/SSA" | "S_ASS" | "S_SSA" => Some(Self::Ass),
            "S_TEXT/UTF8" | "S_TEXT/ASCII" | "S_TEXT/WEBVTT" => Some(Self::Plain),
            _ => None,
        }
    }
}

/// 压缩方式（ContentCompAlgo）
#[derive(Debug, Clone, PartialEq, Eq)]
enum Compression {
    Zlib,
    /// 去掉了每块共同的开头字节，读的时候补回来
    HeaderStripping(Vec<u8>),
}

/// 一条文字字幕轨
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleTrack {
    /// TrackNumber：数据块用它标明属于哪条轨
    pub number: u64,
    pub codec: TextCodec,
    /// 轨道标题（Name）
    pub name: Option<String>,
    /// LanguageBCP47，没有时取 Language（ISO 639-2）；`und` 视为没有
    pub language: Option<String>,
    pub default: bool,
    /// ASS 的文件头（已解压）
    pub private: Vec<u8>,
    /// 作用在数据块上的压缩
    compression: Option<Compression>,
}

/// 音视频轨类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Video,
    Audio,
}

/// 一条视频或音频轨
#[derive(Debug, Clone, PartialEq)]
pub struct MediaTrack {
    pub number: u64,
    pub kind: MediaKind,
    pub codec_id: String,
    /// CodecPrivate（已解压）：avcC、hvcC、AudioSpecificConfig、OpusHead、FLAC 元数据等
    pub private: Vec<u8>,
    pub default: bool,
    pub enabled: bool,
    pub language: Option<String>,
    /// 每帧时长（DefaultDuration，纳秒）
    pub default_duration_ns: Option<u64>,
    pub width: u64,
    pub height: u64,
    pub sample_rate: f64,
    pub channels: u64,
    /// 作用在数据块上的压缩；`Err` 表示有解不了的编码（加密、未知压缩），这条轨用不了
    compression: Result<Option<Compression>, ()>,
}

impl MediaTrack {
    /// 数据块能否解出原始帧
    pub fn decodable(&self) -> bool {
        self.compression.is_ok()
    }
}

/// Cues 里的一个索引点
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CuePoint {
    pub time_ns: i64,
    pub track: u64,
    /// 簇在文件里的绝对位置
    pub cluster: u64,
    /// 数据块相对簇数据起点的位置（CueRelativePosition，可能没有）
    pub relative: Option<u64>,
}

/// 一个音视频帧。用了 lacing 的块拆成多帧，只有第一帧带块的时间戳，后面的帧按序号由调用方推算
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub track: u64,
    /// 块的时间戳（纳秒，显示时间）
    pub block_ns: i64,
    /// 块内第几帧（没有 lacing 时为 0）
    pub lace: u16,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// 一个附件：数据只记位置，用时再读
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    pub mime: String,
    pub(crate) offset: u64,
    pub len: u64,
}

/// 文件头部信息
#[derive(Debug, Clone, Default)]
pub struct Info {
    /// 每个时间戳单位的纳秒数
    timestamp_scale: u64,
    pub subtitles: Vec<SubtitleTrack>,
    pub media: Vec<MediaTrack>,
    pub attachments: Vec<Attachment>,
    /// 片长（纳秒）
    pub duration_ns: Option<i64>,
    /// 第一个簇的位置：扫描字幕从这里开始
    pub first_cluster: Option<u64>,
    /// Cues 元素的位置
    cues_pos: Option<u64>,
    /// Segment 数据的起止（SeekPosition 相对于起点）
    segment_start: u64,
    pub segment_end: Option<u64>,
}

impl Info {
    /// 每个时间戳单位的纳秒数
    pub fn timestamp_scale(&self) -> u64 {
        self.timestamp_scale
    }
}

/// 一条字幕：开始时间与时长（纳秒），文本已解压
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    pub start_ns: i64,
    pub duration_ns: Option<i64>,
    pub data: Vec<u8>,
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_owned())
}

/// 元素头：ID、数据大小（未知大小为 None）、数据起点
#[derive(Debug, Clone, Copy)]
struct Header {
    id: u32,
    size: Option<u64>,
    data_start: u64,
}

impl Header {
    fn end(&self) -> Option<u64> {
        self.size.map(|s| self.data_start.saturating_add(s))
    }
}

/// 读缓冲大小。跳过一个块后，下一次读取会重新填满缓冲：缓冲越大，被跳过的视频数据实际读进来的越多。
/// 番剧压制的视频块多在 10–60 KB，用 4 KB 时实际读入的约为文件的二成以下，用 64 KB 则几乎整片读入
const READ_BUFFER: usize = 4 << 10;

/// 带缓冲的读取：跳过元素用 `seek_relative`，目标在缓冲区内时不丢弃缓冲、不发起新的读取
struct Reader<R> {
    inner: BufReader<R>,
    pos: u64,
}

impl<R: Read + Seek> Reader<R> {
    fn new(inner: R) -> io::Result<Self> {
        let mut inner = BufReader::with_capacity(READ_BUFFER, inner);
        let pos = inner.stream_position()?;
        Ok(Self { inner, pos })
    }

    fn byte(&mut self) -> io::Result<u8> {
        let mut b = [0u8; 1];
        self.inner.read_exact(&mut b)?;
        self.pos += 1;
        Ok(b[0])
    }

    /// 变长整数：返回（去掉长度标记后的值, 字节数, 是否全 1）
    fn vint(&mut self) -> io::Result<(u64, usize, bool)> {
        let first = self.byte()?;
        if first == 0 {
            return Err(invalid("EBML 变长整数超过 8 字节"));
        }
        let len = first.leading_zeros() as usize + 1;
        // 首字节去掉长度标记后剩下的位；8 字节长度时首字节只有标记位（0xFF >> 8 会溢出）
        let mask = 0xFFu8.checked_shr(len as u32).unwrap_or(0);
        let mut value = u64::from(first & mask);
        let mut all_ones = first & mask == mask;
        for _ in 1..len {
            let b = self.byte()?;
            all_ones &= b == 0xFF;
            value = (value << 8) | u64::from(b);
        }
        Ok((value, len, all_ones))
    }

    /// 元素 ID：1–4 字节，保留长度标记位
    fn id(&mut self) -> io::Result<u32> {
        let first = self.byte()?;
        let len = first.leading_zeros() as usize + 1;
        if len > 4 {
            return Err(invalid("EBML 元素 ID 超过 4 字节"));
        }
        let mut id = u32::from(first);
        for _ in 1..len {
            id = (id << 8) | u32::from(self.byte()?);
        }
        Ok(id)
    }

    fn header(&mut self) -> io::Result<Header> {
        let id = self.id()?;
        let (size, _, unknown) = self.vint()?;
        Ok(Header {
            id,
            size: (!unknown).then_some(size),
            data_start: self.pos,
        })
    }

    fn seek(&mut self, pos: u64) -> io::Result<()> {
        if pos != self.pos {
            match i64::try_from(i128::from(pos) - i128::from(self.pos)) {
                Ok(delta) => self.inner.seek_relative(delta)?,
                Err(_) => {
                    self.inner.seek(SeekFrom::Start(pos))?;
                }
            }
            self.pos = pos;
        }
        Ok(())
    }

    fn skip(&mut self, n: u64) -> io::Result<()> {
        let target = self.pos.checked_add(n).ok_or_else(|| invalid("元素大小溢出"))?;
        self.seek(target)
    }

    fn bytes(&mut self, n: u64, max: u64) -> io::Result<Vec<u8>> {
        if n > max {
            return Err(invalid("元素过大"));
        }
        let mut buf = vec![0u8; n as usize];
        self.inner.read_exact(&mut buf)?;
        self.pos += n;
        Ok(buf)
    }

    fn uint(&mut self, h: &Header) -> io::Result<u64> {
        let n = h.size.ok_or_else(|| invalid("整数元素大小未知"))?;
        if n > 8 {
            return Err(invalid("整数元素超过 8 字节"));
        }
        Ok(self.bytes(n, 8)?.iter().fold(0u64, |v, b| (v << 8) | u64::from(*b)))
    }

    fn float(&mut self, h: &Header) -> io::Result<f64> {
        match h.size {
            Some(4) => {
                let b = self.bytes(4, 4)?;
                Ok(f64::from(f32::from_be_bytes([b[0], b[1], b[2], b[3]])))
            }
            Some(8) => {
                let b = self.bytes(8, 8)?;
                Ok(f64::from_be_bytes(b.try_into().map_err(|_| invalid("浮点数"))?))
            }
            Some(0) => Ok(0.0),
            _ => Err(invalid("浮点元素大小不对")),
        }
    }

    fn string(&mut self, h: &Header) -> io::Result<String> {
        let raw = self.bytes(h.size.ok_or_else(|| invalid("字符串元素大小未知"))?, MAX_META)?;
        let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
        Ok(String::from_utf8_lossy(&raw[..end]).trim().to_owned())
    }

    fn binary(&mut self, h: &Header, max: u64) -> io::Result<Vec<u8>> {
        self.bytes(h.size.ok_or_else(|| invalid("二进制元素大小未知"))?, max)
    }

    /// 逐个读取 `[start, end)` 内的子元素；回调负责读完或跳过数据，这里统一定位到下一个元素
    fn children(&mut self, end: u64, mut f: impl FnMut(&mut Self, Header) -> io::Result<()>) -> io::Result<()> {
        while self.pos < end {
            let h = self.header()?;
            let child_end = h.end().ok_or_else(|| invalid("子元素大小未知"))?;
            if child_end > end {
                return Err(invalid("子元素超出父元素"));
            }
            f(self, h)?;
            self.seek(child_end)?;
        }
        Ok(())
    }
}

/// 读出文字字幕轨、附件等头部信息。不是 Matroska 文件时返回 `Ok(None)`
pub fn probe(path: &Path) -> io::Result<Option<Info>> {
    let file = File::open(path)?;
    let mut r = Reader::new(file)?;
    probe_reader(&mut r)
}

fn probe_reader<R: Read + Seek>(r: &mut Reader<R>) -> io::Result<Option<Info>> {
    let head = match r.header() {
        Ok(h) if h.id == EBML_HEADER => h,
        Ok(_) | Err(_) => return Ok(None),
    };
    r.skip(head.size.ok_or_else(|| invalid("EBML 头大小未知"))?)?;
    // EBML 头之后可能有 Void 等填充，找到第一个 Segment
    let segment = loop {
        let h = r.header()?;
        if h.id == SEGMENT {
            break h;
        }
        r.skip(h.size.ok_or_else(|| invalid("Segment 之前的元素大小未知"))?)?;
    };
    let mut info = Info {
        timestamp_scale: 1_000_000,
        segment_start: segment.data_start,
        segment_end: segment.end(),
        ..Info::default()
    };
    let (mut seen_info, mut seen_tracks, mut seen_attachments) = (false, false, false);
    let mut seek_targets: Vec<(u32, u64)> = Vec::new();
    let end = info.segment_end.unwrap_or(u64::MAX);

    // 顺序读 Segment 开头的元素，读到第一个簇为止
    while r.pos < end {
        let at = r.pos;
        let h = match r.header() {
            Ok(h) => h,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        };
        if h.id == CLUSTER {
            info.first_cluster = Some(at);
            break;
        }
        let Some(child_end) = h.end() else { break };
        match h.id {
            SEEK_HEAD => read_seek_head(r, child_end, &mut seek_targets)?,
            INFO => {
                read_info(r, child_end, &mut info)?;
                seen_info = true;
            }
            TRACKS => {
                read_tracks(r, child_end, &mut info)?;
                seen_tracks = true;
            }
            ATTACHMENTS => {
                read_attachments(r, child_end, &mut info)?;
                seen_attachments = true;
            }
            CUES => info.cues_pos = Some(at),
            _ => {}
        }
        r.seek(child_end)?;
    }

    // 簇之后的元素（有的封装器把附件、轨道信息放在文件末尾）：按 SeekHead 跳过去读。
    // SeekHead 也可能指向另一个 SeekHead，最多再跟一层
    let mut followed_seek_head = false;
    let mut i = 0;
    while i < seek_targets.len() {
        let (id, rel) = seek_targets[i];
        i += 1;
        let wanted = match id {
            INFO => !seen_info,
            TRACKS => !seen_tracks,
            ATTACHMENTS => !seen_attachments,
            SEEK_HEAD => !followed_seek_head,
            CUES => info.cues_pos.is_none(),
            _ => false,
        };
        let Some(pos) = info.segment_start.checked_add(rel) else { continue };
        if !wanted || pos >= end {
            continue;
        }
        // Cues 只记位置，转封装时才读
        if id == CUES {
            info.cues_pos = Some(pos);
            continue;
        }
        let res = (|| {
            r.seek(pos)?;
            let h = r.header()?;
            let child_end = h.end().ok_or_else(|| invalid("元素大小未知"))?;
            if h.id != id {
                return Ok(());
            }
            match id {
                INFO => {
                    read_info(r, child_end, &mut info)?;
                    seen_info = true;
                }
                TRACKS => {
                    read_tracks(r, child_end, &mut info)?;
                    seen_tracks = true;
                }
                ATTACHMENTS => {
                    read_attachments(r, child_end, &mut info)?;
                    seen_attachments = true;
                }
                _ => {
                    followed_seek_head = true;
                    read_seek_head(r, child_end, &mut seek_targets)?;
                }
            }
            Ok::<(), io::Error>(())
        })();
        // 文件末尾的元素可能还没下载到：读不到就算了
        if let Err(e) = res {
            tracing::debug!(error = %e, "读取 Matroska 末尾元素失败");
        }
    }
    Ok(Some(info))
}

fn read_seek_head<R: Read + Seek>(r: &mut Reader<R>, end: u64, out: &mut Vec<(u32, u64)>) -> io::Result<()> {
    r.children(end, |r, h| {
        if h.id != SEEK {
            return Ok(());
        }
        let child_end = h.end().unwrap_or(h.data_start);
        let (mut id, mut pos) = (None, None);
        r.children(child_end, |r, h| {
            match h.id {
                SEEK_ID => {
                    let raw = r.binary(&h, 4)?;
                    id = Some(raw.iter().fold(0u32, |v, b| (v << 8) | u32::from(*b)));
                }
                SEEK_POSITION => pos = Some(r.uint(&h)?),
                _ => {}
            }
            Ok(())
        })?;
        if let (Some(id), Some(pos)) = (id, pos)
            && out.len() < 256
        {
            out.push((id, pos));
        }
        Ok(())
    })
}

fn read_info<R: Read + Seek>(r: &mut Reader<R>, end: u64, info: &mut Info) -> io::Result<()> {
    let mut duration = None;
    r.children(end, |r, h| {
        match h.id {
            TIMESTAMP_SCALE => {
                let scale = r.uint(&h)?;
                if scale > 0 {
                    info.timestamp_scale = scale;
                }
            }
            DURATION => duration = Some(r.float(&h)?),
            _ => {}
        }
        Ok(())
    })?;
    // Duration 以时间戳单位计
    if let Some(d) = duration.filter(|d: &f64| d.is_finite() && *d > 0.0) {
        info.duration_ns = Some((d * info.timestamp_scale as f64) as i64);
    }
    Ok(())
}

fn read_tracks<R: Read + Seek>(r: &mut Reader<R>, end: u64, info: &mut Info) -> io::Result<()> {
    r.children(end, |r, h| {
        if h.id == TRACK_ENTRY {
            let entry_end = h.end().unwrap_or(h.data_start);
            match read_track_entry(r, entry_end)? {
                Some(Track::Subtitle(t)) => info.subtitles.push(t),
                Some(Track::Media(t)) => info.media.push(t),
                None => {}
            }
        }
        Ok(())
    })
}

enum Track {
    Subtitle(SubtitleTrack),
    Media(MediaTrack),
}

fn read_track_entry<R: Read + Seek>(r: &mut Reader<R>, end: u64) -> io::Result<Option<Track>> {
    let (mut number, mut kind, mut codec_id) = (0u64, 0u64, String::new());
    let (mut name, mut lang, mut lang_bcp47) = (None, None, None);
    // FlagDefault、FlagEnabled 的缺省值是 1
    let (mut default, mut enabled) = (true, true);
    let mut private = Vec::new();
    let mut default_duration = None;
    let (mut width, mut height, mut sample_rate, mut channels) = (0u64, 0u64, 8000.0f64, 1u64);
    // （作用范围, 压缩）：只支持一层压缩，加密轨道整条跳过
    let mut encodings: Vec<(u64, Option<Compression>)> = Vec::new();
    r.children(end, |r, h| {
        match h.id {
            TRACK_NUMBER => number = r.uint(&h)?,
            TRACK_TYPE => kind = r.uint(&h)?,
            CODEC_ID => codec_id = r.string(&h)?,
            CODEC_PRIVATE => private = r.binary(&h, MAX_META)?,
            NAME => name = Some(r.string(&h)?),
            LANGUAGE => lang = Some(r.string(&h)?),
            LANGUAGE_BCP47 => lang_bcp47 = Some(r.string(&h)?),
            FLAG_DEFAULT => default = r.uint(&h)? != 0,
            FLAG_ENABLED => enabled = r.uint(&h)? != 0,
            DEFAULT_DURATION => default_duration = Some(r.uint(&h)?).filter(|d| *d > 0),
            VIDEO => {
                let v_end = h.end().unwrap_or(h.data_start);
                r.children(v_end, |r, h| {
                    match h.id {
                        PIXEL_WIDTH => width = r.uint(&h)?,
                        PIXEL_HEIGHT => height = r.uint(&h)?,
                        _ => {}
                    }
                    Ok(())
                })?;
            }
            AUDIO => {
                let a_end = h.end().unwrap_or(h.data_start);
                r.children(a_end, |r, h| {
                    match h.id {
                        SAMPLING_FREQUENCY => sample_rate = r.float(&h)?,
                        CHANNELS => channels = r.uint(&h)?,
                        _ => {}
                    }
                    Ok(())
                })?;
            }
            CONTENT_ENCODINGS => {
                let enc_end = h.end().unwrap_or(h.data_start);
                r.children(enc_end, |r, h| {
                    if h.id == CONTENT_ENCODING {
                        encodings.push(read_content_encoding(r, h.end().unwrap_or(h.data_start))?);
                    }
                    Ok(())
                })?;
            }
            _ => {}
        }
        Ok(())
    })?;
    if number == 0 {
        return Ok(None);
    }
    // 解不了的编码（加密、未知压缩算法、多层压缩）：数据块用不了
    let mut compression: Result<Option<Compression>, ()> = Ok(None);
    if encodings.len() > 1 || encodings.iter().any(|(_, c)| c.is_none()) {
        compression = Err(());
    } else if let Some((scope, Some(c))) = encodings.into_iter().next() {
        // 作用范围：1 = 数据块，2 = CodecPrivate
        // CodecPrivate 解压失败只影响这一条轨，不影响读其他轨
        if scope & 2 != 0 {
            match decompress(&c, &private, MAX_META) {
                Ok(p) => private = p,
                Err(_) => compression = Err(()),
            }
        }
        if scope & 1 != 0 && compression.is_ok() {
            compression = Ok(Some(c));
        }
    }
    let clean = |s: Option<String>| s.filter(|s| !s.is_empty());
    let language = clean(lang_bcp47).or(clean(lang)).filter(|l| !l.eq_ignore_ascii_case("und"));
    let media_kind = match kind {
        TRACK_TYPE_VIDEO => Some(MediaKind::Video),
        TRACK_TYPE_AUDIO => Some(MediaKind::Audio),
        _ => None,
    };
    if let Some(kind) = media_kind {
        return Ok(Some(Track::Media(MediaTrack {
            number,
            kind,
            codec_id,
            private,
            default,
            enabled,
            language,
            default_duration_ns: default_duration,
            width,
            height,
            sample_rate,
            channels,
            compression,
        })));
    }
    let Some(codec) = TextCodec::from_codec_id(&codec_id) else { return Ok(None) };
    let Ok(compression) = compression else { return Ok(None) };
    if kind != TRACK_TYPE_SUBTITLE {
        return Ok(None);
    }
    Ok(Some(Track::Subtitle(SubtitleTrack {
        number,
        codec,
        name: clean(name),
        language,
        default,
        private,
        compression,
    })))
}

/// 一个 ContentEncoding：（作用范围, 压缩方式；不支持时为 None）
fn read_content_encoding<R: Read + Seek>(r: &mut Reader<R>, end: u64) -> io::Result<(u64, Option<Compression>)> {
    let (mut scope, mut kind) = (1u64, 0u64);
    let (mut algo, mut settings) = (0u64, Vec::new());
    r.children(end, |r, h| {
        match h.id {
            CONTENT_ENCODING_SCOPE => scope = r.uint(&h)?,
            CONTENT_ENCODING_TYPE => kind = r.uint(&h)?,
            CONTENT_COMPRESSION => {
                let comp_end = h.end().unwrap_or(h.data_start);
                r.children(comp_end, |r, h| {
                    match h.id {
                        CONTENT_COMP_ALGO => algo = r.uint(&h)?,
                        CONTENT_COMP_SETTINGS => settings = r.binary(&h, MAX_META)?,
                        _ => {}
                    }
                    Ok(())
                })?;
            }
            _ => {}
        }
        Ok(())
    })?;
    // 类型 0 = 压缩，1 = 加密；算法 0 = zlib，3 = 去头
    let compression = match (kind, algo) {
        (0, 0) => Some(Compression::Zlib),
        (0, 3) => Some(Compression::HeaderStripping(settings)),
        _ => None,
    };
    Ok((scope, compression))
}

fn decompress(c: &Compression, data: &[u8], max: u64) -> io::Result<Vec<u8>> {
    match c {
        Compression::HeaderStripping(head) => {
            let mut out = Vec::with_capacity(head.len() + data.len());
            out.extend_from_slice(head);
            out.extend_from_slice(data);
            Ok(out)
        }
        Compression::Zlib => {
            let mut out = Vec::new();
            // 多读一个字节用来判断是否超限，防止压缩炸弹
            flate2::read::ZlibDecoder::new(data).take(max + 1).read_to_end(&mut out)?;
            if out.len() as u64 > max {
                return Err(invalid("解压后过大"));
            }
            Ok(out)
        }
    }
}

fn read_attachments<R: Read + Seek>(r: &mut Reader<R>, end: u64, info: &mut Info) -> io::Result<()> {
    r.children(end, |r, h| {
        if h.id != ATTACHED_FILE {
            return Ok(());
        }
        let file_end = h.end().unwrap_or(h.data_start);
        let (mut name, mut mime, mut data) = (String::new(), String::new(), None);
        r.children(file_end, |r, h| {
            match h.id {
                FILE_NAME => name = r.string(&h)?,
                FILE_MIME_TYPE => mime = r.string(&h)?,
                FILE_DATA => data = h.size.map(|len| (h.data_start, len)),
                _ => {}
            }
            Ok(())
        })?;
        if let Some((offset, len)) = data
            && !name.is_empty()
            && info.attachments.len() < 1024
        {
            info.attachments.push(Attachment { name, mime, offset, len });
        }
        Ok(())
    })
}

/// 读出一个附件的数据
pub fn read_attachment(path: &Path, att: &Attachment) -> io::Result<Vec<u8>> {
    if att.len > MAX_ATTACHMENT {
        return Err(invalid("附件过大"));
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(att.offset))?;
    let mut buf = vec![0u8; att.len as usize];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

/// 扫描所有簇，取出指定字幕轨的全部字幕。文件截断（下载中）或结构损坏时返回已读到的部分；
/// 其他读取错误（网络盘断开等）返回错误，免得残缺的结果被当成完整的写进缓存
pub fn read_subtitles(path: &Path, info: &Info, tracks: &[u64]) -> io::Result<HashMap<u64, Vec<Cue>>> {
    let file = File::open(path)?;
    let mut r = Reader::new(file)?;
    read_subtitles_reader(&mut r, info, tracks)
}

fn read_subtitles_reader<R: Read + Seek>(r: &mut Reader<R>, info: &Info, tracks: &[u64]) -> io::Result<HashMap<u64, Vec<Cue>>> {
    let wanted: HashMap<u64, &SubtitleTrack> = info.subtitles.iter().filter(|t| tracks.contains(&t.number)).map(|t| (t.number, t)).collect();
    let mut out: HashMap<u64, Vec<Cue>> = wanted.keys().map(|n| (*n, Vec::new())).collect();
    if wanted.is_empty() {
        return Ok(out);
    }
    let mut sizes: HashMap<u64, usize> = HashMap::new();
    match scan_clusters(r, info, &wanted, &mut out, &mut sizes) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {}
        Err(e) if e.kind() == io::ErrorKind::InvalidData => tracing::debug!(error = %e, "Matroska 结构损坏，使用已读到的字幕"),
        Err(e) => return Err(e),
    }
    for cues in out.values_mut() {
        // 交错封装时顺序基本就是时间顺序；排一次，再给没写时长的字幕补上
        cues.sort_by_key(|c| c.start_ns);
        for i in 0..cues.len() {
            if cues[i].duration_ns.is_none() {
                let next = cues.get(i + 1).map(|n| n.start_ns - cues[i].start_ns).filter(|d| *d > 0);
                cues[i].duration_ns = Some(next.unwrap_or(DEFAULT_DURATION_NS).min(DEFAULT_DURATION_NS));
            }
        }
    }
    Ok(out)
}

fn scan_clusters<R: Read + Seek>(
    r: &mut Reader<R>,
    info: &Info,
    wanted: &HashMap<u64, &SubtitleTrack>,
    out: &mut HashMap<u64, Vec<Cue>>,
    sizes: &mut HashMap<u64, usize>,
) -> io::Result<()> {
    let Some(start) = info.first_cluster else { return Ok(()) };
    let end = info.segment_end.unwrap_or(u64::MAX);
    r.seek(start)?;
    let scale = i64::try_from(info.timestamp_scale).unwrap_or(1_000_000);
    let mut cluster_ts: i64 = 0;
    // 簇当作“打开的容器”处理：不跳过、直接读它的子元素，这样未知大小的簇（直播录制常见）也能读
    while r.pos < end {
        let h = r.header()?;
        match h.id {
            CLUSTER => {
                cluster_ts = 0;
                continue;
            }
            CLUSTER_TIMESTAMP => cluster_ts = i64::try_from(r.uint(&h)?).unwrap_or(0),
            SIMPLE_BLOCK => {
                let size = h.size.ok_or_else(|| invalid("数据块大小未知"))?;
                // SimpleBlock 没有时长：读完整条轨后用下一条的开始时间补
                if let Some((track, cue)) = parse_block(r, size, cluster_ts, scale, wanted)? {
                    push_cue(track, cue, out, sizes);
                }
            }
            BLOCK_GROUP => {
                let group_end = h.end().ok_or_else(|| invalid("BlockGroup 大小未知"))?;
                read_block_group(r, group_end, cluster_ts, scale, wanted, out, sizes)?;
            }
            _ => {
                // 簇以外的顶层元素（Cues、Tags、末尾的附件等）与簇里其他元素：整体跳过
                let size = h.size.ok_or_else(|| invalid("元素大小未知"))?;
                r.skip(size)?;
            }
        }
        if let Some(e) = h.end() {
            r.seek(e)?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn read_block_group<R: Read + Seek>(
    r: &mut Reader<R>,
    end: u64,
    cluster_ts: i64,
    scale: i64,
    wanted: &HashMap<u64, &SubtitleTrack>,
    out: &mut HashMap<u64, Vec<Cue>>,
    sizes: &mut HashMap<u64, usize>,
) -> io::Result<()> {
    // Block 与 BlockDuration 的先后不固定：先读完整个组
    let mut block: Option<(u64, Cue)> = None;
    let mut duration: Option<u64> = None;
    r.children(end, |r, h| {
        match h.id {
            BLOCK => {
                let size = h.size.unwrap_or(0);
                block = parse_block(r, size, cluster_ts, scale, wanted)?;
            }
            BLOCK_DURATION => duration = Some(r.uint(&h)?),
            _ => {}
        }
        Ok(())
    })?;
    if let Some((track, mut cue)) = block {
        cue.duration_ns = duration.and_then(|d| i64::try_from(d).ok()).map(|d| d.saturating_mul(scale));
        push_cue(track, cue, out, sizes);
    }
    Ok(())
}

fn push_cue(track: u64, cue: Cue, out: &mut HashMap<u64, Vec<Cue>>, sizes: &mut HashMap<u64, usize>) {
    let total = sizes.entry(track).or_default();
    if *total + cue.data.len() > MAX_TRACK_TEXT {
        return;
    }
    *total += cue.data.len();
    out.entry(track).or_default().push(cue);
}

/// 读一个 Block / SimpleBlock：不是要的轨道时只读块头（调用方负责跳到元素末尾）
fn parse_block<R: Read + Seek>(
    r: &mut Reader<R>,
    size: u64,
    cluster_ts: i64,
    scale: i64,
    wanted: &HashMap<u64, &SubtitleTrack>,
) -> io::Result<Option<(u64, Cue)>> {
    let start = r.pos;
    let (track, _, _) = r.vint()?;
    let Some(t) = wanted.get(&track) else { return Ok(None) };
    let mut ts = [0u8; 2];
    ts[0] = r.byte()?;
    ts[1] = r.byte()?;
    let flags = r.byte()?;
    // 字幕不会用 lacing（多帧合一块）；遇到就跳过这一块
    if flags & 0x06 != 0 {
        return Ok(None);
    }
    let header = r.pos - start;
    // 损坏的块只跳过这一块（调用方会定位到元素末尾），不中断整个扫描
    let Some(len) = size.checked_sub(header) else { return Ok(None) };
    if len > MAX_SUBTITLE_BLOCK {
        return Ok(None);
    }
    let raw = r.bytes(len, MAX_SUBTITLE_BLOCK)?;
    let data = match &t.compression {
        Some(c) => match decompress(c, &raw, MAX_SUBTITLE_BLOCK) {
            Ok(d) => d,
            Err(_) => return Ok(None),
        },
        None => raw,
    };
    let rel = i64::from(i16::from_be_bytes(ts));
    let start_ns = cluster_ts.saturating_add(rel).saturating_mul(scale).max(0);
    Ok(Some((
        track,
        Cue {
            start_ns,
            duration_ns: None,
            data,
        },
    )))
}

/// 读出 Cues 索引。没有 Cues（下载中的文件、少数封装器不写）时返回空表
pub fn read_cues(path: &Path, info: &Info) -> io::Result<Vec<CuePoint>> {
    let file = File::open(path)?;
    let mut r = Reader::new(file)?;
    read_cues_reader(&mut r, info)
}

fn read_cues_reader<R: Read + Seek>(r: &mut Reader<R>, info: &Info) -> io::Result<Vec<CuePoint>> {
    let Some(pos) = info.cues_pos else { return Ok(Vec::new()) };
    r.seek(pos)?;
    let h = match r.header() {
        Ok(h) if h.id == CUES => h,
        Ok(_) => return Ok(Vec::new()),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let size = h.size.ok_or_else(|| invalid("Cues 大小未知"))?;
    if size > MAX_CUES {
        return Err(invalid("Cues 过大"));
    }
    let end = h.data_start + size;
    let scale = i64::try_from(info.timestamp_scale).unwrap_or(1_000_000);
    let mut out = Vec::new();
    r.children(end, |r, h| {
        if h.id != CUE_POINT {
            return Ok(());
        }
        let point_end = h.end().unwrap_or(h.data_start);
        let mut time = None;
        let mut positions = Vec::new();
        r.children(point_end, |r, h| {
            match h.id {
                CUE_TIME => time = Some(r.uint(&h)?),
                CUE_TRACK_POSITIONS => {
                    let pos_end = h.end().unwrap_or(h.data_start);
                    let (mut track, mut cluster, mut relative) = (None, None, None);
                    r.children(pos_end, |r, h| {
                        match h.id {
                            CUE_TRACK => track = Some(r.uint(&h)?),
                            CUE_CLUSTER_POSITION => cluster = Some(r.uint(&h)?),
                            CUE_RELATIVE_POSITION => relative = Some(r.uint(&h)?),
                            _ => {}
                        }
                        Ok(())
                    })?;
                    if let (Some(track), Some(cluster)) = (track, cluster) {
                        positions.push((track, cluster, relative));
                    }
                }
                _ => {}
            }
            Ok(())
        })?;
        let Some(time) = time.and_then(|t| i64::try_from(t).ok()) else {
            return Ok(());
        };
        for (track, cluster, relative) in positions {
            let Some(cluster) = info.segment_start.checked_add(cluster) else { continue };
            out.push(CuePoint {
                time_ns: time.saturating_mul(scale),
                track,
                cluster,
                relative,
            });
        }
        Ok(())
    })?;
    Ok(out)
}

/// 找出簇里某条轨、某个时间戳的数据块的位置（SimpleBlock 或 BlockGroup 元素的起点）
pub fn find_block(path: &Path, info: &Info, cluster: u64, track: u64, time_ns: i64) -> io::Result<Option<u64>> {
    let file = File::open(path)?;
    let mut r = Reader::new(file)?;
    find_block_reader(&mut r, info, cluster, track, time_ns)
}

fn find_block_reader<R: Read + Seek>(r: &mut Reader<R>, info: &Info, cluster: u64, track: u64, time_ns: i64) -> io::Result<Option<u64>> {
    let mut found = None;
    walk_blocks(r, info, cluster, None, |r, b| {
        let (t, ts) = block_head(r)?;
        if t != track {
            return Ok(Walk::Next);
        }
        let ns = b.cluster_ts.saturating_add(ts).saturating_mul(b.scale);
        if ns == time_ns {
            found = Some(b.element);
            return Ok(Walk::Stop);
        }
        // 同一个簇里时间已经超过，或者走到了下一个簇：不在这里
        if ns > time_ns || b.clusters_seen > 1 {
            return Ok(Walk::Stop);
        }
        Ok(Walk::Next)
    })?;
    Ok(found)
}

/// 读出 `[from, to)` 范围内起始的数据块里指定轨道的帧。`cluster` 是 `from` 所在簇的位置（要从它读出簇时间戳）；
/// `to` 为空时读到文件末尾。文件截断时返回已读到的部分
pub fn read_frames(path: &Path, info: &Info, cluster: u64, from: u64, to: Option<u64>, tracks: &[&MediaTrack]) -> io::Result<Vec<Frame>> {
    let file = File::open(path)?;
    let mut r = Reader::new(file)?;
    read_frames_reader(&mut r, info, cluster, from, to, tracks, false)
}

/// 一条轨在文件里的第一帧（AC-3 这类没有 CodecPrivate 的编码，参数要从帧头读）。
/// 只在开头的两个簇里找：没有数据的轨不必扫完整个文件
pub fn first_frame(path: &Path, info: &Info, track: &MediaTrack) -> io::Result<Option<Vec<u8>>> {
    let Some(cluster) = info.first_cluster else {
        return Ok(None);
    };
    let file = File::open(path)?;
    let mut r = Reader::new(file)?;
    let frames = read_frames_reader(&mut r, info, cluster, cluster, None, &[track], true)?;
    Ok(frames.into_iter().next().map(|f| f.data))
}

/// 一次读出的帧数据总量上限
const MAX_RANGE: usize = 512 << 20;

fn read_frames_reader<R: Read + Seek>(
    r: &mut Reader<R>,
    info: &Info,
    cluster: u64,
    from: u64,
    to: Option<u64>,
    tracks: &[&MediaTrack],
    first_only: bool,
) -> io::Result<Vec<Frame>> {
    let mut out = Vec::new();
    let mut total = 0usize;
    let res = walk_blocks(r, info, cluster, to, |r, b| {
        if b.element < from {
            return Ok(Walk::Next);
        }
        if first_only && b.clusters_seen > 2 {
            return Ok(Walk::Stop);
        }
        let start = r.pos;
        let (track, rel) = block_head(r)?;
        let Some(t) = tracks.iter().find(|t| t.number == track) else {
            return Ok(Walk::Next);
        };
        let flags = r.byte()?;
        let keyframe = match b.simple {
            true => flags & 0x80 != 0,
            false => !b.has_reference,
        };
        let header = r.pos - start;
        let len = b.size.checked_sub(header).ok_or_else(|| invalid("数据块大小不对"))?;
        if len > MAX_FRAME {
            return Err(invalid("数据块过大"));
        }
        let raw = r.bytes(len, MAX_FRAME)?;
        let block_ns = b.cluster_ts.saturating_add(rel).saturating_mul(b.scale);
        let comp = t.compression.as_ref().map_err(|_| invalid("轨道数据无法解码"))?;
        for (i, data) in split_lacing(flags, &raw)?.into_iter().enumerate() {
            let data = match comp {
                Some(c) => decompress(c, data, MAX_FRAME)?,
                None => data.to_vec(),
            };
            total += data.len();
            if total > MAX_RANGE {
                return Err(invalid("一次读取的数据过多"));
            }
            out.push(Frame {
                track,
                block_ns,
                lace: u16::try_from(i).unwrap_or(u16::MAX),
                keyframe,
                data,
            });
        }
        Ok(if first_only { Walk::Stop } else { Walk::Next })
    });
    match res {
        Ok(()) => Ok(out),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(out),
        Err(e) => Err(e),
    }
}

/// 读块头：轨道号与相对簇的时间戳（之后的读取位置在 flags 字节上）
fn block_head<R: Read + Seek>(r: &mut Reader<R>) -> io::Result<(u64, i64)> {
    let (track, _, _) = r.vint()?;
    let ts = [r.byte()?, r.byte()?];
    Ok((track, i64::from(i16::from_be_bytes(ts))))
}

/// 拆开 lacing（一块多帧）：Xiph、固定大小、EBML 三种
fn split_lacing(flags: u8, raw: &[u8]) -> io::Result<Vec<&[u8]>> {
    let lacing = (flags >> 1) & 0x03;
    if lacing == 0 {
        return Ok(vec![raw]);
    }
    let bad = || invalid("lacing 数据不对");
    let count = usize::from(*raw.first().ok_or_else(bad)?) + 1;
    let mut p = 1usize;
    let mut sizes: Vec<usize> = Vec::with_capacity(count);
    match lacing {
        // Xiph：每个大小是一串 255 加最后一个小于 255 的字节
        1 => {
            for _ in 0..count - 1 {
                let mut n = 0usize;
                loop {
                    let b = *raw.get(p).ok_or_else(bad)?;
                    p += 1;
                    n += usize::from(b);
                    if b != 255 {
                        break;
                    }
                }
                sizes.push(n);
            }
        }
        // 固定大小：平均分
        2 => {
            let rest = raw.len() - p;
            if rest == 0 || !rest.is_multiple_of(count) {
                return Err(bad());
            }
            return Ok(raw[p..].chunks(rest / count).collect());
        }
        // EBML：第一个是无符号变长整数，之后是与前一个的差（有符号）
        _ => {
            let (first, n) = read_vint_slice(raw.get(p..).ok_or_else(bad)?).ok_or_else(bad)?;
            p += n;
            let mut prev = i64::try_from(first).map_err(|_| bad())?;
            sizes.push(usize::try_from(prev).map_err(|_| bad())?);
            for _ in 1..count - 1 {
                let (v, n) = read_vint_slice(raw.get(p..).ok_or_else(bad)?).ok_or_else(bad)?;
                p += n;
                // 有符号：减去该长度下的中间值
                let bias = (1i64 << (7 * n - 1)) - 1;
                let delta = i64::try_from(v).map_err(|_| bad())? - bias;
                prev = prev.checked_add(delta).ok_or_else(bad)?;
                sizes.push(usize::try_from(prev).map_err(|_| bad())?);
            }
        }
    }
    let used = sizes.iter().try_fold(p, |a, n| a.checked_add(*n)).ok_or_else(bad)?;
    let last = raw.len().checked_sub(used).ok_or_else(bad)?;
    sizes.push(last);
    let mut out = Vec::with_capacity(count);
    for n in sizes {
        let end = p.checked_add(n).ok_or_else(bad)?;
        out.push(raw.get(p..end).ok_or_else(bad)?);
        p = end;
    }
    Ok(out)
}

/// 从切片读 EBML 变长整数：（值, 字节数）
fn read_vint_slice(b: &[u8]) -> Option<(u64, usize)> {
    let first = *b.first()?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    let mask = 0xFFu8.checked_shr(len as u32).unwrap_or(0);
    let mut v = u64::from(first & mask);
    for i in 1..len {
        v = (v << 8) | u64::from(*b.get(i)?);
    }
    Some((v, len))
}

enum Walk {
    Next,
    Stop,
}

/// 遍历到的一个数据块
struct BlockAt {
    /// SimpleBlock 或 BlockGroup 元素的起点
    element: u64,
    /// Block 数据的大小
    size: u64,
    simple: bool,
    /// BlockGroup 里有 ReferenceBlock（不是关键帧）
    has_reference: bool,
    cluster_ts: i64,
    scale: i64,
    /// 已经进入的簇的个数（从 1 开始）
    clusters_seen: u32,
}

/// 从 `cluster` 开始按顺序遍历数据块，直到回调要求停下、元素起点到达 `to` 或文件结束。
/// 回调被调用时读取位置在 Block 数据的开头；回调不必读完，这里统一定位到下一个元素
fn walk_blocks<R: Read + Seek>(
    r: &mut Reader<R>,
    info: &Info,
    cluster: u64,
    to: Option<u64>,
    mut f: impl FnMut(&mut Reader<R>, &BlockAt) -> io::Result<Walk>,
) -> io::Result<()> {
    let end = info.segment_end.unwrap_or(u64::MAX).min(to.unwrap_or(u64::MAX));
    let scale = i64::try_from(info.timestamp_scale).unwrap_or(1_000_000);
    r.seek(cluster)?;
    let mut cluster_ts: i64 = 0;
    let mut clusters_seen = 0u32;
    while r.pos < end {
        let element = r.pos;
        let h = r.header()?;
        match h.id {
            CLUSTER => {
                cluster_ts = 0;
                clusters_seen += 1;
                continue;
            }
            CLUSTER_TIMESTAMP => cluster_ts = i64::try_from(r.uint(&h)?).unwrap_or(0),
            SIMPLE_BLOCK => {
                let size = h.size.ok_or_else(|| invalid("数据块大小未知"))?;
                let b = BlockAt {
                    element,
                    size,
                    simple: true,
                    has_reference: false,
                    cluster_ts,
                    scale,
                    clusters_seen,
                };
                if let Walk::Stop = f(r, &b)? {
                    return Ok(());
                }
            }
            BLOCK_GROUP => {
                let group_end = h.end().ok_or_else(|| invalid("BlockGroup 大小未知"))?;
                // 先找出 Block 的位置和有没有 ReferenceBlock，再交给回调
                let (mut block, mut has_reference) = (None, false);
                r.children(group_end, |_, h| {
                    match h.id {
                        BLOCK => block = Some((h.data_start, h.size.unwrap_or(0))),
                        REFERENCE_BLOCK => has_reference = true,
                        _ => {}
                    }
                    Ok(())
                })?;
                if let Some((data_start, size)) = block {
                    r.seek(data_start)?;
                    let b = BlockAt {
                        element,
                        size,
                        simple: false,
                        has_reference,
                        cluster_ts,
                        scale,
                        clusters_seen,
                    };
                    if let Walk::Stop = f(r, &b)? {
                        return Ok(());
                    }
                }
            }
            _ => {
                let size = h.size.ok_or_else(|| invalid("元素大小未知"))?;
                r.skip(size)?;
            }
        }
        if let Some(e) = h.end() {
            r.seek(e)?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    /// 测试用的 EBML 写入：编码一个元素
    pub fn el(id: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = id_bytes(id);
        out.extend(size_bytes(payload.len() as u64));
        out.extend_from_slice(payload);
        out
    }

    /// 未知大小的元素头（8 字节全 1）
    pub fn el_unknown(id: u32) -> Vec<u8> {
        let mut out = id_bytes(id);
        out.extend([0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        out
    }

    fn id_bytes(id: u32) -> Vec<u8> {
        let b = id.to_be_bytes();
        let skip = b.iter().position(|x| *x != 0).unwrap_or(3);
        b[skip..].to_vec()
    }

    fn size_bytes(n: u64) -> Vec<u8> {
        // 固定用 8 字节编码，省得算长度；读取端要能处理任意长度
        let mut b = n.to_be_bytes();
        b[0] = 0x01;
        b.to_vec()
    }

    pub fn uint(id: u32, v: u64) -> Vec<u8> {
        let b = v.to_be_bytes();
        let skip = b.iter().position(|x| *x != 0).unwrap_or(7);
        el(id, &b[skip..])
    }

    pub fn text(id: u32, s: &str) -> Vec<u8> {
        el(id, s.as_bytes())
    }

    fn cat(parts: &[Vec<u8>]) -> Vec<u8> {
        parts.concat()
    }

    pub fn block(track: u8, rel: i16, data: &[u8]) -> Vec<u8> {
        let mut b = vec![0x80 | track];
        b.extend(rel.to_be_bytes());
        b.push(0);
        b.extend_from_slice(data);
        b
    }

    fn zlib(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data).expect("zlib");
        e.finish().expect("zlib")
    }

    pub const ASS_HEADER: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,FZLanTing,60\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

    /// 一个小 MKV：视频轨 1、ASS 轨 2（BlockGroup 带时长）、zlib 压缩的 SRT 轨 3（SimpleBlock 无时长）、
    /// PGS 轨 4（图形字幕，应跳过）；附件放在簇之后，靠 SeekHead 找到；第二个簇大小未知
    pub fn sample_mkv() -> Vec<u8> {
        let tracks = el(
            TRACKS,
            &cat(&[
                el(
                    TRACK_ENTRY,
                    &cat(&[
                        uint(TRACK_NUMBER, 1),
                        uint(0x73C5, 1),
                        uint(TRACK_TYPE, 1),
                        text(CODEC_ID, "V_MPEG4/ISO/AVC"),
                        el(0xE0, &cat(&[uint(0xB0, 1920), uint(0xBA, 1080)])),
                    ]),
                ),
                el(
                    TRACK_ENTRY,
                    &cat(&[
                        uint(TRACK_NUMBER, 2),
                        uint(0x73C5, 2),
                        uint(TRACK_TYPE, 0x11),
                        text(CODEC_ID, "S_TEXT/ASS"),
                        el(CODEC_PRIVATE, ASS_HEADER.as_bytes()),
                        text(NAME, "简日双语"),
                        text(LANGUAGE, "chi"),
                    ]),
                ),
                el(
                    TRACK_ENTRY,
                    &cat(&[
                        uint(TRACK_NUMBER, 3),
                        uint(0x73C5, 3),
                        uint(TRACK_TYPE, 0x11),
                        text(CODEC_ID, "S_TEXT/UTF8"),
                        text(LANGUAGE, "jpn"),
                        uint(FLAG_DEFAULT, 0),
                        el(
                            CONTENT_ENCODINGS,
                            &el(
                                CONTENT_ENCODING,
                                &cat(&[uint(CONTENT_ENCODING_SCOPE, 1), el(CONTENT_COMPRESSION, &uint(CONTENT_COMP_ALGO, 0))]),
                            ),
                        ),
                    ]),
                ),
                el(
                    TRACK_ENTRY,
                    &cat(&[uint(TRACK_NUMBER, 4), uint(0x73C5, 4), uint(TRACK_TYPE, 0x11), text(CODEC_ID, "S_HDMV/PGS")]),
                ),
            ]),
        );
        let info = el(INFO, &cat(&[uint(TIMESTAMP_SCALE, 1_000_000), text(0x4D80, "test"), text(0x5741, "test")]));
        let cluster1 = el(
            CLUSTER,
            &cat(&[
                uint(CLUSTER_TIMESTAMP, 0),
                el(SIMPLE_BLOCK, &block(1, 0, &[0u8; 5000])),
                el(
                    BLOCK_GROUP,
                    &cat(&[
                        uint(BLOCK_DURATION, 2500),
                        el(BLOCK, &block(2, 1000, "0,0,Default,,0,0,0,,第一句，带逗号".as_bytes())),
                    ]),
                ),
                el(SIMPLE_BLOCK, &block(3, 1500, &zlib("こんにちは".as_bytes()))),
                el(SIMPLE_BLOCK, &block(4, 1500, &[1, 2, 3])),
            ]),
        );
        let mut cluster2 = el_unknown(CLUSTER);
        cluster2.extend(cat(&[
            uint(CLUSTER_TIMESTAMP, 10_000),
            el(SIMPLE_BLOCK, &block(1, 0, &[0u8; 3000])),
            el(SIMPLE_BLOCK, &block(3, 500, &zlib("さようなら".as_bytes()))),
            el(
                BLOCK_GROUP,
                &cat(&[el(BLOCK, &block(2, -200, "1,0,Default,,0,0,0,,第二句".as_bytes())), uint(BLOCK_DURATION, 1000)]),
            ),
        ]));
        let attachments = el(
            ATTACHMENTS,
            &cat(&[
                el(
                    ATTACHED_FILE,
                    &cat(&[text(FILE_NAME, "FZLanTing.ttf"), text(FILE_MIME_TYPE, "font/ttf"), el(FILE_DATA, b"FONTDATA")]),
                ),
                el(ATTACHED_FILE, &cat(&[text(FILE_NAME, "cover.jpg"), el(FILE_DATA, b"JPG")])),
            ]),
        );
        // SeekHead 里写 Info、Tracks、附件、第一个簇相对 Segment 数据起点的位置（与 mkvmerge 一致）。
        // SeekHead 本身长度固定（位置用 8 字节写），先算出各部分的偏移
        let seek = |id: u32, pos: u64| el(SEEK, &cat(&[el(SEEK_ID, &id.to_be_bytes()), el(SEEK_POSITION, &pos.to_be_bytes())]));
        let seek_head_for = |info_at: u64, tracks_at: u64, cluster_at: u64, att_at: u64| {
            el(
                SEEK_HEAD,
                &cat(&[
                    seek(INFO, info_at),
                    seek(TRACKS, tracks_at),
                    seek(CLUSTER, cluster_at),
                    seek(ATTACHMENTS, att_at),
                ]),
            )
        };
        let seek_len = seek_head_for(0, 0, 0, 0).len() as u64;
        let tracks_at = seek_len + info.len() as u64;
        let cluster_at = tracks_at + tracks.len() as u64;
        let att_at = cluster_at + cluster1.len() as u64;
        // 未知大小的簇一直延伸到 Segment 末尾：附件放进第二个簇前面不行，所以放在第一个簇之后、第二个簇之前
        let body = cat(&[
            seek_head_for(seek_len, tracks_at, cluster_at, att_at),
            info,
            tracks,
            cluster1,
            attachments,
            cluster2,
        ]);
        // 完整的 EBML 头：EBMLVersion、ReadVersion、MaxIDLength、MaxSizeLength、DocType、DocTypeVersion、DocTypeReadVersion
        let header = el(
            EBML_HEADER,
            &cat(&[
                uint(0x4286, 1),
                uint(0x42F7, 1),
                uint(0x42F2, 4),
                uint(0x42F3, 8),
                text(0x4282, "matroska"),
                uint(0x4287, 4),
                uint(0x4285, 2),
            ]),
        );
        cat(&[header, el(SEGMENT, &body)])
    }

    #[test]
    fn reads_tracks_attachments_and_cues() {
        let data = sample_mkv();
        let mut r = Reader::new(Cursor::new(data.clone())).expect("reader");
        let info = probe_reader(&mut r).expect("probe").expect("是 mkv");
        let numbers: Vec<u64> = info.subtitles.iter().map(|t| t.number).collect();
        assert_eq!(numbers, vec![2, 3], "只要文字字幕轨");
        let ass = &info.subtitles[0];
        assert_eq!(
            (ass.codec, ass.name.as_deref(), ass.language.as_deref(), ass.default),
            (TextCodec::Ass, Some("简日双语"), Some("chi"), true)
        );
        assert_eq!(ass.private, ASS_HEADER.as_bytes());
        assert!(!info.subtitles[1].default);
        let names: Vec<&str> = info.attachments.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["FZLanTing.ttf", "cover.jpg"], "簇之后的附件靠 SeekHead 找到");
        let font = &info.attachments[0];
        let off = font.offset as usize;
        assert_eq!(&data[off..off + font.len as usize], b"FONTDATA");

        let mut r = Reader::new(Cursor::new(data)).expect("reader");
        let cues = read_subtitles_reader(&mut r, &info, &[2, 3]).expect("read");
        let ass: Vec<(i64, Option<i64>, String)> = cues[&2]
            .iter()
            .map(|c| (c.start_ns, c.duration_ns, String::from_utf8_lossy(&c.data).into_owned()))
            .collect();
        assert_eq!(
            ass,
            vec![
                (1_000_000_000, Some(2_500_000_000), "0,0,Default,,0,0,0,,第一句，带逗号".to_owned()),
                (9_800_000_000, Some(1_000_000_000), "1,0,Default,,0,0,0,,第二句".to_owned()),
            ]
        );
        let srt: Vec<(i64, Option<i64>, String)> = cues[&3]
            .iter()
            .map(|c| (c.start_ns, c.duration_ns, String::from_utf8_lossy(&c.data).into_owned()))
            .collect();
        assert_eq!(
            srt,
            vec![
                (1_500_000_000, Some(DEFAULT_DURATION_NS), "こんにちは".to_owned()),
                (10_500_000_000, Some(DEFAULT_DURATION_NS), "さようなら".to_owned()),
            ],
            "zlib 解压，没写时长的补上"
        );
    }

    /// 用 matroska-demuxer（独立实现）读同一个文件，取出的字幕时间与内容应一致
    fn cross_check(path: &Path) -> usize {
        let info = probe(path).expect("probe").expect("mkv");
        let numbers: Vec<u64> = info.subtitles.iter().map(|t| t.number).collect();
        let ours = read_subtitles(path, &info, &numbers).expect("read");
        let mut demux = matroska_demuxer::MatroskaFile::open(File::open(path).expect("open")).expect("demuxer open");
        let scale = demux.info().timestamp_scale().get() as i64;
        let mut theirs: HashMap<u64, Vec<(i64, Vec<u8>)>> = HashMap::new();
        let mut frame = matroska_demuxer::Frame::default();
        while demux.next_frame(&mut frame).unwrap_or(false) {
            if let Some(t) = info.subtitles.iter().find(|t| t.number == frame.track) {
                let data = match &t.compression {
                    Some(c) => decompress(c, &frame.data, MAX_SUBTITLE_BLOCK).expect("decompress"),
                    None => frame.data.clone(),
                };
                theirs.entry(frame.track).or_default().push((frame.timestamp as i64 * scale, data));
            }
        }
        let mut total = 0;
        for n in numbers {
            let mut a: Vec<(i64, Vec<u8>)> = ours[&n].iter().map(|c| (c.start_ns, c.data.clone())).collect();
            let mut b = theirs.remove(&n).unwrap_or_default();
            a.sort();
            b.sort();
            assert_eq!(a, b, "轨道 {n} 与 matroska-demuxer 不一致");
            total += a.len();
        }
        total
    }

    #[test]
    fn matches_matroska_demuxer() {
        let tmp = tempfile::tempdir().expect("tmp");
        let path = tmp.path().join("a.mkv");
        std::fs::write(&path, sample_mkv()).expect("w");
        assert_eq!(cross_check(&path), 4);
    }

    /// 真实文件对照：`ANINEST_TEST_MKV=<文件> cargo test --lib real_file -- --ignored --nocapture`
    #[test]
    #[ignore = "需要本机的 MKV 文件"]
    fn real_file_matches_matroska_demuxer() {
        let path = std::env::var("ANINEST_TEST_MKV").expect("设置 ANINEST_TEST_MKV");
        let started = std::time::Instant::now();
        let n = cross_check(Path::new(&path));
        println!("{n} 条字幕一致，用时 {:?}", started.elapsed());
    }

    /// 统计实际从底层读了多少字节
    struct Counting<R> {
        inner: R,
        read: std::rc::Rc<std::cell::Cell<u64>>,
    }

    impl<R: Read> Read for Counting<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.read.set(self.read.get() + n as u64);
            Ok(n)
        }
    }

    impl<R: Seek> Seek for Counting<R> {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.inner.seek(pos)
        }
    }

    #[test]
    fn scan_skips_most_video_data() {
        // 50 个簇，每簇 24 个 20 KB 视频块、48 个 400 字节音频块、1 条字幕（与常见番剧压制的块大小相当）
        let tracks = el(
            TRACKS,
            &cat(&[
                el(
                    TRACK_ENTRY,
                    &cat(&[uint(TRACK_NUMBER, 1), uint(TRACK_TYPE, 1), text(CODEC_ID, "V_MPEG4/ISO/AVC")]),
                ),
                el(TRACK_ENTRY, &cat(&[uint(TRACK_NUMBER, 2), uint(TRACK_TYPE, 2), text(CODEC_ID, "A_AAC")])),
                el(
                    TRACK_ENTRY,
                    &cat(&[
                        uint(TRACK_NUMBER, 3),
                        uint(TRACK_TYPE, 0x11),
                        text(CODEC_ID, "S_TEXT/ASS"),
                        el(CODEC_PRIVATE, ASS_HEADER.as_bytes()),
                    ]),
                ),
            ]),
        );
        let mut clusters = Vec::new();
        for c in 0..50u64 {
            let mut body = uint(CLUSTER_TIMESTAMP, c * 1000);
            for i in 0..24i16 {
                body.extend(el(SIMPLE_BLOCK, &block(1, i * 41, &[0u8; 20 << 10])));
                body.extend(el(SIMPLE_BLOCK, &block(2, i * 41, &[0u8; 400])));
                body.extend(el(SIMPLE_BLOCK, &block(2, i * 41 + 20, &[0u8; 400])));
            }
            body.extend(el(
                BLOCK_GROUP,
                &cat(&[el(BLOCK, &block(3, 0, b"0,0,Default,,0,0,0,,x")), uint(BLOCK_DURATION, 500)]),
            ));
            clusters.extend(el(CLUSTER, &body));
        }
        let header = el(EBML_HEADER, &text(0x4282, "matroska"));
        let data = cat(&[header, el(SEGMENT, &cat(&[tracks, clusters]))]);
        let total = data.len() as u64;
        let read = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut r = Reader::new(Counting {
            inner: Cursor::new(data),
            read: read.clone(),
        })
        .expect("reader");
        let info = probe_reader(&mut r).expect("probe").expect("mkv");
        let cues = read_subtitles_reader(&mut r, &info, &[3]).expect("read");
        assert_eq!(cues[&3].len(), 50);
        let ratio = read.get() as f64 / total as f64;
        assert!(ratio < 0.35, "实际读入 {:.0}% 的文件", ratio * 100.0);
    }

    #[test]
    fn header_stripping_is_restored() {
        let c = Compression::HeaderStripping(b"0,0,".to_vec());
        assert_eq!(decompress(&c, b"Default", 100).expect("ok"), b"0,0,Default");
        assert!(decompress(&Compression::Zlib, &zlib(&[b'a'; 200]), 100).is_err(), "超过上限报错");
    }

    #[test]
    fn non_matroska_is_none() {
        let mut r = Reader::new(Cursor::new(b"\x00\x00\x00\x18ftypmp42".to_vec())).expect("reader");
        assert!(probe_reader(&mut r).expect("ok").is_none());
        let mut r = Reader::new(Cursor::new(Vec::new())).expect("reader");
        assert!(probe_reader(&mut r).expect("ok").is_none());
    }

    #[test]
    fn truncated_file_keeps_what_was_read() {
        let data = sample_mkv();
        let mut r = Reader::new(Cursor::new(data.clone())).expect("reader");
        let info = probe_reader(&mut r).expect("probe").expect("mkv");
        // 截在第二个簇中间：第一个簇的字幕还在
        let cut = data.len() - 40;
        let mut r = Reader::new(Cursor::new(data[..cut].to_vec())).expect("reader");
        let cues = read_subtitles_reader(&mut r, &info, &[2]).expect("read");
        assert_eq!(cues[&2].len(), 1);
    }

    #[test]
    fn garbage_never_panics() {
        let base = sample_mkv();
        // 逐字节篡改：每种篡改都不能 panic，也不能因为假的大小而一次分配巨大内存
        for i in 0..base.len() {
            for v in [0x00u8, 0xFF, 0x01, 0x80] {
                let mut d = base.clone();
                d[i] = v;
                let mut r = Reader::new(Cursor::new(d.clone())).expect("reader");
                if let Ok(Some(info)) = probe_reader(&mut r) {
                    let numbers: Vec<u64> = info.subtitles.iter().map(|t| t.number).collect();
                    let mut r = Reader::new(Cursor::new(d)).expect("reader");
                    let _ = read_subtitles_reader(&mut r, &info, &numbers);
                }
            }
        }
    }

    /// 带 Cues 的小 MKV：视频轨 1（簇不从关键帧开始）、音频轨 2（Xiph lacing）。返回（数据, 第二个关键帧块的位置）
    fn av_mkv() -> (Vec<u8>, u64) {
        let tracks = el(
            TRACKS,
            &cat(&[
                el(
                    TRACK_ENTRY,
                    &cat(&[
                        uint(TRACK_NUMBER, 1),
                        uint(TRACK_TYPE, 1),
                        text(CODEC_ID, "V_MPEG4/ISO/AVC"),
                        el(CODEC_PRIVATE, &[1, 0x64, 0, 0x28, 0xFF, 0xE0, 0]),
                        uint(DEFAULT_DURATION, 40_000_000),
                        el(VIDEO, &cat(&[uint(PIXEL_WIDTH, 1920), uint(PIXEL_HEIGHT, 1080)])),
                    ]),
                ),
                el(
                    TRACK_ENTRY,
                    &cat(&[
                        uint(TRACK_NUMBER, 2),
                        uint(TRACK_TYPE, 2),
                        text(CODEC_ID, "A_AAC"),
                        el(CODEC_PRIVATE, &[0x11, 0x90]),
                        uint(FLAG_DEFAULT, 0),
                        el(AUDIO, &cat(&[el(SAMPLING_FREQUENCY, &48000f64.to_be_bytes()), uint(CHANNELS, 2)])),
                    ]),
                ),
            ]),
        );
        let info = el(INFO, &cat(&[uint(TIMESTAMP_SCALE, 1_000_000), el(DURATION, &3000f64.to_be_bytes())]));
        let keyframe = |track: u8, rel: i16, data: &[u8]| {
            let mut b = block(track, rel, data);
            b[3] = 0x80;
            b
        };
        // 音频块：Xiph lacing，三帧 2、3、4 字节
        let laced = {
            let mut b = vec![0x82, 0, 0, 0x02, 2, 2, 3];
            b.extend_from_slice(&[0xA1, 0xA1, 0xA2, 0xA2, 0xA2, 0xA3, 0xA3, 0xA3, 0xA3]);
            b
        };
        let cluster1 = el(
            CLUSTER,
            &cat(&[
                uint(CLUSTER_TIMESTAMP, 0),
                el(SIMPLE_BLOCK, &keyframe(1, 0, b"I0")),
                el(SIMPLE_BLOCK, &laced),
                // BlockGroup 带 ReferenceBlock：不是关键帧
                el(BLOCK_GROUP, &cat(&[el(BLOCK, &block(1, 40, b"P1")), el(REFERENCE_BLOCK, &[0xD8])])),
            ]),
        );
        // 第二个簇从非关键帧开始，关键帧在中间（BlockGroup、没有 ReferenceBlock）
        let cluster2_head = cat(&[uint(CLUSTER_TIMESTAMP, 1000), el(SIMPLE_BLOCK, &block(1, 0, b"P2"))]);
        let key_group = el(BLOCK_GROUP, &el(BLOCK, &block(1, 1000, b"I3")));
        let cluster2 = el(CLUSTER, &cat(&[cluster2_head.clone(), key_group, el(SIMPLE_BLOCK, &block(2, 1010, b"A4"))]));
        let cue = |time: u64, cluster: u64| {
            el(
                CUE_POINT,
                &cat(&[
                    uint(CUE_TIME, time),
                    el(
                        CUE_TRACK_POSITIONS,
                        &cat(&[uint(CUE_TRACK, 1), el(CUE_CLUSTER_POSITION, &cluster.to_be_bytes())]),
                    ),
                ]),
            )
        };
        let cues_for = |c1: u64, c2: u64| el(CUES, &cat(&[cue(0, c1), cue(2000, c2)]));
        let cues_len = cues_for(0, 0).len() as u64;
        let c1 = info.len() as u64 + tracks.len() as u64 + cues_len;
        let c2 = c1 + cluster1.len() as u64;
        let body = cat(&[info, tracks, cues_for(c1, c2), cluster1, cluster2]);
        let header = el(EBML_HEADER, &text(0x4282, "matroska"));
        let segment = el(SEGMENT, &body);
        let segment_start = (header.len() + segment.len() - body.len()) as u64;
        // 关键帧 BlockGroup 的位置：第二个簇的数据起点（簇头 12 字节）+ 前面的元素
        let key_at = segment_start + c2 + 12 + cluster2_head.len() as u64;
        (cat(&[header, segment]), key_at)
    }

    #[test]
    fn reads_media_tracks_cues_and_frames() {
        let (data, key_at) = av_mkv();
        let mut r = Reader::new(Cursor::new(data.clone())).expect("reader");
        let info = probe_reader(&mut r).expect("probe").expect("mkv");
        assert_eq!(info.duration_ns, Some(3_000_000_000));
        let video = info.media.iter().find(|t| t.kind == MediaKind::Video).expect("video");
        assert_eq!((video.width, video.height, video.default_duration_ns), (1920, 1080, Some(40_000_000)));
        let audio = info.media.iter().find(|t| t.kind == MediaKind::Audio).expect("audio");
        assert_eq!((audio.sample_rate, audio.channels, audio.default), (48000.0, 2, false));

        let cues = read_cues_reader(&mut r, &info).expect("cues");
        assert_eq!(cues.iter().map(|c| c.time_ns).collect::<Vec<_>>(), vec![0, 2_000_000_000]);
        let found = find_block_reader(&mut r, &info, cues[1].cluster, 1, 2_000_000_000).expect("find");
        assert_eq!(found, Some(key_at), "找到簇中间的关键帧");

        let all = read_frames_reader(&mut r, &info, cues[0].cluster, cues[0].cluster, None, &[video, audio], false).expect("frames");
        let got: Vec<(u64, i64, u16, bool, Vec<u8>)> = all
            .iter()
            .map(|f| (f.track, f.block_ns / 1_000_000, f.lace, f.keyframe, f.data.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                (1, 0, 0, true, b"I0".to_vec()),
                (2, 0, 0, false, vec![0xA1, 0xA1]),
                (2, 0, 1, false, vec![0xA2, 0xA2, 0xA2]),
                (2, 0, 2, false, vec![0xA3; 4]),
                (1, 40, 0, false, b"P1".to_vec()),
                (1, 1000, 0, false, b"P2".to_vec()),
                (1, 2000, 0, true, b"I3".to_vec()),
                (2, 2010, 0, false, b"A4".to_vec()),
            ]
        );
        // 按字节范围切：到关键帧之前、从关键帧开始
        let head = read_frames_reader(&mut r, &info, cues[0].cluster, cues[0].cluster, Some(key_at), &[video], false).expect("head");
        assert_eq!(
            head.iter().map(|f| f.data.clone()).collect::<Vec<_>>(),
            vec![b"I0".to_vec(), b"P1".to_vec(), b"P2".to_vec()]
        );
        let tail = read_frames_reader(&mut r, &info, cues[1].cluster, key_at, None, &[video], false).expect("tail");
        assert_eq!(tail.iter().map(|f| f.data.clone()).collect::<Vec<_>>(), vec![b"I3".to_vec()]);
    }

    #[test]
    fn lacing_variants() {
        // 固定大小：两帧各 3 字节
        assert_eq!(
            split_lacing(0x04, &[1, 1, 2, 3, 4, 5, 6]).expect("fixed"),
            vec![&[1u8, 2, 3][..], &[4, 5, 6][..]]
        );
        // EBML：三帧 2、3、1 字节；第一个大小 0x82 = 2，差值 +1 写成 0x80 + 63 + 1
        let raw = [2, 0x82, 0xC0, 9, 9, 8, 8, 8, 7];
        assert_eq!(split_lacing(0x06, &raw).expect("ebml"), vec![&[9u8, 9][..], &[8, 8, 8][..], &[7][..]]);
        assert!(split_lacing(0x02, &[3, 255, 255]).is_err(), "大小超出数据");
        assert!(split_lacing(0x04, &[1, 1, 2, 3]).is_err(), "不能平均分");
        assert!(split_lacing(0x04, &[0]).is_err(), "只有帧数、没有数据");
    }

    #[test]
    fn media_reading_never_panics() {
        let (base, _) = av_mkv();
        for i in 0..base.len() {
            for v in [0x00u8, 0xFF, 0x01, 0x80, 0x7F] {
                let mut d = base.clone();
                d[i] = v;
                let mut r = Reader::new(Cursor::new(d)).expect("reader");
                let Ok(Some(info)) = probe_reader(&mut r) else { continue };
                let tracks: Vec<&MediaTrack> = info.media.iter().collect();
                if let Ok(cues) = read_cues_reader(&mut r, &info) {
                    for c in cues {
                        let _ = find_block_reader(&mut r, &info, c.cluster, c.track, c.time_ns);
                        let _ = read_frames_reader(&mut r, &info, c.cluster, c.cluster, None, &tracks, false);
                    }
                }
                if let Some(first) = info.first_cluster {
                    let _ = read_frames_reader(&mut r, &info, first, first, None, &tracks, false);
                }
            }
        }
    }
}
