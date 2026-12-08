//! 分片 MP4（fMP4 / CMAF 风格）写入：HLS 用的初始化段（ftyp + moov）与媒体段（moof + mdat）。
//!
//! 只写播放需要的盒子，不写 edts：显示时间直接用源文件的时间戳，解码时间由调用方算好。
//! 参考：ISO/IEC 14496-12（ISOBMFF）、14496-15（avcC / hvcC）、AV1 ISOBMFF 绑定、Opus / FLAC 的 MP4 封装规范。

/// 一个盒子：4 字节大小 + 类型 + 内容
pub fn boxed(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 8);
    out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

/// FullBox：内容前加 1 字节版本、3 字节标志
pub fn full(kind: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(payload.len() + 4);
    p.push(version);
    p.extend_from_slice(&flags.to_be_bytes()[1..]);
    p.extend_from_slice(payload);
    boxed(kind, &p)
}

const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

fn matrix() -> Vec<u8> {
    MATRIX.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// 轨道的样本描述
#[derive(Debug, Clone)]
pub enum SampleEntry {
    /// 视频：`avc1`、`hvc1`、`av01`，配置盒（avcC / hvcC / av1C）原样放进去
    Video {
        fourcc: [u8; 4],
        width: u16,
        height: u16,
        config: Vec<u8>,
    },
    /// 音频：`mp4a`（esds）、`fLaC`（dfLa）、`Opus`（dOps）、`ac-3`（dac3）、`ec-3`（dec3）
    Audio {
        fourcc: [u8; 4],
        channels: u16,
        sample_rate: u32,
        config: Vec<u8>,
    },
}

#[derive(Debug, Clone)]
pub struct TrackInit {
    pub id: u32,
    pub timescale: u32,
    pub entry: SampleEntry,
}

impl TrackInit {
    fn is_video(&self) -> bool {
        matches!(self.entry, SampleEntry::Video { .. })
    }
}

/// 初始化段：ftyp + moov（不含样本，mvex 声明后面是分片）
pub fn init_segment(tracks: &[TrackInit]) -> Vec<u8> {
    let mut ftyp = Vec::new();
    ftyp.extend_from_slice(b"iso6");
    ftyp.extend_from_slice(&0u32.to_be_bytes());
    for b in [b"iso6", b"cmfc", b"isom", b"mp41"] {
        ftyp.extend_from_slice(b);
    }
    let mut moov = mvhd(tracks.iter().map(|t| t.id).max().unwrap_or(0) + 1);
    for t in tracks {
        moov.extend(trak(t));
    }
    let mvex: Vec<u8> = tracks
        .iter()
        .flat_map(|t| {
            let mut p = Vec::new();
            p.extend_from_slice(&t.id.to_be_bytes());
            p.extend_from_slice(&1u32.to_be_bytes()); // default_sample_description_index
            p.extend_from_slice(&[0u8; 12]); // 缺省时长、大小、标志：每个样本在 trun 里写
            full(b"trex", 0, 0, &p)
        })
        .collect();
    moov.extend(boxed(b"mvex", &mvex));
    let mut out = boxed(b"ftyp", &ftyp);
    out.extend(boxed(b"moov", &moov));
    out
}

fn mvhd(next_track: u32) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&[0u8; 8]); // 创建、修改时间
    p.extend_from_slice(&1000u32.to_be_bytes());
    p.extend_from_slice(&0u32.to_be_bytes()); // 时长未知
    p.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // rate 1.0
    p.extend_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
    p.extend_from_slice(&[0u8; 10]);
    p.extend(matrix());
    p.extend_from_slice(&[0u8; 24]);
    p.extend_from_slice(&next_track.to_be_bytes());
    full(b"mvhd", 0, 0, &p)
}

fn trak(t: &TrackInit) -> Vec<u8> {
    let (width, height) = match &t.entry {
        SampleEntry::Video { width, height, .. } => (u32::from(*width), u32::from(*height)),
        SampleEntry::Audio { .. } => (0, 0),
    };
    let mut tkhd = Vec::new();
    tkhd.extend_from_slice(&[0u8; 8]);
    tkhd.extend_from_slice(&t.id.to_be_bytes());
    tkhd.extend_from_slice(&[0u8; 4]);
    tkhd.extend_from_slice(&0u32.to_be_bytes()); // 时长
    tkhd.extend_from_slice(&[0u8; 8]);
    tkhd.extend_from_slice(&0u16.to_be_bytes()); // layer
    tkhd.extend_from_slice(&0u16.to_be_bytes()); // alternate_group
    tkhd.extend_from_slice(&(if t.is_video() { 0u16 } else { 0x0100 }).to_be_bytes());
    tkhd.extend_from_slice(&[0u8; 2]);
    tkhd.extend(matrix());
    tkhd.extend_from_slice(&(width << 16).to_be_bytes());
    tkhd.extend_from_slice(&(height << 16).to_be_bytes());
    // 标志 3：轨道启用、用于播放
    let mut out = full(b"tkhd", 0, 3, &tkhd);

    let mut mdhd = Vec::new();
    mdhd.extend_from_slice(&[0u8; 8]);
    mdhd.extend_from_slice(&t.timescale.to_be_bytes());
    mdhd.extend_from_slice(&0u32.to_be_bytes());
    mdhd.extend_from_slice(&0x55C4u16.to_be_bytes()); // 语言 und
    mdhd.extend_from_slice(&[0u8; 2]);
    let (handler, name): (&[u8; 4], &[u8]) = if t.is_video() {
        (b"vide", b"VideoHandler\0")
    } else {
        (b"soun", b"SoundHandler\0")
    };
    let mut hdlr = vec![0u8; 4];
    hdlr.extend_from_slice(handler);
    hdlr.extend_from_slice(&[0u8; 12]);
    hdlr.extend_from_slice(name);
    let media_header = if t.is_video() {
        full(b"vmhd", 0, 1, &[0u8; 8])
    } else {
        full(b"smhd", 0, 0, &[0u8; 4])
    };
    let dref = full(b"dref", 0, 0, &[&1u32.to_be_bytes()[..], &full(b"url ", 0, 1, &[])].concat());
    let mut stsd = 1u32.to_be_bytes().to_vec();
    stsd.extend(sample_entry(&t.entry));
    let stbl = [
        full(b"stsd", 0, 0, &stsd),
        full(b"stts", 0, 0, &0u32.to_be_bytes()),
        full(b"stsc", 0, 0, &0u32.to_be_bytes()),
        full(b"stsz", 0, 0, &[0u8; 8]),
        full(b"stco", 0, 0, &0u32.to_be_bytes()),
    ]
    .concat();
    let minf = [media_header, boxed(b"dinf", &dref), boxed(b"stbl", &stbl)].concat();
    let mdia = [full(b"mdhd", 0, 0, &mdhd), full(b"hdlr", 0, 0, &hdlr), boxed(b"minf", &minf)].concat();
    out.extend(boxed(b"mdia", &mdia));
    boxed(b"trak", &out)
}

fn sample_entry(e: &SampleEntry) -> Vec<u8> {
    match e {
        SampleEntry::Video { fourcc, width, height, config } => {
            let mut p = vec![0u8; 6];
            p.extend_from_slice(&1u16.to_be_bytes()); // data_reference_index
            p.extend_from_slice(&[0u8; 16]);
            p.extend_from_slice(&width.to_be_bytes());
            p.extend_from_slice(&height.to_be_bytes());
            p.extend_from_slice(&0x0048_0000u32.to_be_bytes()); // 72 dpi
            p.extend_from_slice(&0x0048_0000u32.to_be_bytes());
            p.extend_from_slice(&[0u8; 4]);
            p.extend_from_slice(&1u16.to_be_bytes()); // frame_count
            p.extend_from_slice(&[0u8; 32]); // compressorname
            p.extend_from_slice(&0x0018u16.to_be_bytes()); // depth
            p.extend_from_slice(&0xFFFFu16.to_be_bytes());
            let config_kind: &[u8; 4] = match fourcc {
                b"avc1" => b"avcC",
                b"hvc1" => b"hvcC",
                _ => b"av1C",
            };
            p.extend(boxed(config_kind, config));
            boxed(fourcc, &p)
        }
        SampleEntry::Audio {
            fourcc,
            channels,
            sample_rate,
            config,
        } => {
            let mut p = vec![0u8; 6];
            p.extend_from_slice(&1u16.to_be_bytes());
            p.extend_from_slice(&[0u8; 8]);
            p.extend_from_slice(&channels.to_be_bytes());
            p.extend_from_slice(&16u16.to_be_bytes()); // samplesize
            p.extend_from_slice(&[0u8; 4]);
            // 16.16 定点：超过 65535 Hz 的写 0（FLAC 规范如此，真实采样率在 dfLa 里）
            let rate = if *sample_rate <= 0xFFFF { sample_rate << 16 } else { 0 };
            p.extend_from_slice(&rate.to_be_bytes());
            p.extend(config.iter().copied());
            boxed(fourcc, &p)
        }
    }
}

/// `esds`：AAC 的 AudioSpecificConfig 包进 ES 描述符
pub fn esds(asc: &[u8]) -> Vec<u8> {
    fn desc(tag: u8, body: &[u8]) -> Vec<u8> {
        // 长度用 4 字节的扩展写法（0x80 0x80 0x80 n），兼容性最好
        let n = body.len() as u32;
        let mut out = vec![
            tag,
            0x80 | ((n >> 21) & 0x7F) as u8,
            0x80 | ((n >> 14) & 0x7F) as u8,
            0x80 | ((n >> 7) & 0x7F) as u8,
            (n & 0x7F) as u8,
        ];
        out.extend_from_slice(body);
        out
    }
    let mut dcd = vec![0x40, 0x15]; // MPEG-4 音频，音频流
    dcd.extend_from_slice(&[0u8; 3]); // bufferSizeDB
    dcd.extend_from_slice(&0u32.to_be_bytes()); // maxBitrate
    dcd.extend_from_slice(&0u32.to_be_bytes()); // avgBitrate
    dcd.extend(desc(0x05, asc));
    let mut es = vec![0, 1, 0]; // ES_ID、标志
    es.extend(desc(0x04, &dcd));
    es.extend(desc(0x06, &[0x02]));
    full(b"esds", 0, 0, &desc(0x03, &es))
}

/// 一个样本
#[derive(Debug, Clone)]
pub struct Sample {
    pub duration: u32,
    pub keyframe: bool,
    /// 显示时间减解码时间（可为负，trun 用版本 1）
    pub cts: i32,
    pub data: Vec<u8>,
}

/// 一条轨在这个分片里的样本
#[derive(Debug, Clone)]
pub struct TrackFragment {
    pub id: u32,
    pub video: bool,
    /// 第一个样本的解码时间（轨道时间刻度）
    pub base_time: u64,
    pub samples: Vec<Sample>,
}

/// 媒体段：moof + mdat。各轨数据在 mdat 里依次排列
pub fn media_segment(sequence: u32, tracks: &[TrackFragment]) -> Vec<u8> {
    // data_offset 取决于 moof 的长度，而 moof 长度与 data_offset 的值无关：先按 0 算一遍长度
    let moof_len = moof(sequence, tracks, 0).len();
    let moof = moof(sequence, tracks, moof_len + 8);
    let data_len: usize = tracks.iter().flat_map(|t| &t.samples).map(|s| s.data.len()).sum();
    let mut out = Vec::with_capacity(moof.len() + 8 + data_len);
    out.extend(moof);
    out.extend_from_slice(&((data_len + 8) as u32).to_be_bytes());
    out.extend_from_slice(b"mdat");
    for t in tracks {
        for s in &t.samples {
            out.extend_from_slice(&s.data);
        }
    }
    out
}

fn moof(sequence: u32, tracks: &[TrackFragment], first_data: usize) -> Vec<u8> {
    let mut p = full(b"mfhd", 0, 0, &sequence.to_be_bytes());
    let mut data_at = first_data;
    for t in tracks {
        // 0x020000：数据偏移以 moof 为基准
        let tfhd = full(b"tfhd", 0, 0x02_0000, &t.id.to_be_bytes());
        let tfdt = full(b"tfdt", 1, 0, &t.base_time.to_be_bytes());
        // 0x1 数据偏移、0x100 时长、0x200 大小、0x400 标志、0x800 显示时间偏移（视频）
        let mut flags = 0x1 | 0x100 | 0x200 | 0x400;
        if t.video {
            flags |= 0x800;
        }
        let mut trun = Vec::new();
        trun.extend_from_slice(&(t.samples.len() as u32).to_be_bytes());
        trun.extend_from_slice(&(data_at as i32).to_be_bytes());
        for s in &t.samples {
            trun.extend_from_slice(&s.duration.to_be_bytes());
            trun.extend_from_slice(&(s.data.len() as u32).to_be_bytes());
            // 关键帧：不依赖其他帧；其他：依赖其他帧、不是同步样本
            let sample_flags: u32 = if s.keyframe { 0x0200_0000 } else { 0x0101_0000 };
            trun.extend_from_slice(&sample_flags.to_be_bytes());
            if t.video {
                trun.extend_from_slice(&s.cts.to_be_bytes());
            }
            data_at += s.data.len();
        }
        let traf = [tfhd, tfdt, full(b"trun", 1, flags, &trun)].concat();
        p.extend(boxed(b"traf", &traf));
    }
    boxed(b"moof", &p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 按盒子结构读：（类型, 内容）
    fn children(mut b: &[u8]) -> Vec<([u8; 4], &[u8])> {
        let mut out = Vec::new();
        while b.len() >= 8 {
            let n = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
            out.push(([b[4], b[5], b[6], b[7]], &b[8..n]));
            b = &b[n..];
        }
        out
    }

    #[test]
    fn segment_offsets_point_into_mdat() {
        let tracks = vec![
            TrackFragment {
                id: 1,
                video: true,
                base_time: 0,
                samples: vec![
                    Sample {
                        duration: 40,
                        keyframe: true,
                        cts: 0,
                        data: vec![1; 10],
                    },
                    Sample {
                        duration: 40,
                        keyframe: false,
                        cts: -40,
                        data: vec![2; 5],
                    },
                ],
            },
            TrackFragment {
                id: 2,
                video: false,
                base_time: 7,
                samples: vec![Sample {
                    duration: 1024,
                    keyframe: true,
                    cts: 0,
                    data: vec![3; 4],
                }],
            },
        ];
        let seg = media_segment(5, &tracks);
        let top = children(&seg);
        assert_eq!(top.iter().map(|(k, _)| *k).collect::<Vec<_>>(), vec![*b"moof", *b"mdat"]);
        let moof_len = top[0].1.len() + 8;
        let trafs: Vec<_> = children(top[0].1).into_iter().filter(|(k, _)| k == b"traf").collect();
        assert_eq!(trafs.len(), 2);
        let offset = |traf: &[u8]| {
            let trun = children(traf).into_iter().find(|(k, _)| k == b"trun").expect("trun").1;
            i32::from_be_bytes([trun[8], trun[9], trun[10], trun[11]]) as usize
        };
        assert_eq!(seg[offset(trafs[0].1)], 1, "视频数据紧跟在 mdat 头后面");
        assert_eq!(offset(trafs[0].1), moof_len + 8);
        assert_eq!(seg[offset(trafs[1].1)], 3, "音频数据在视频之后");
    }

    #[test]
    fn init_segment_layout() {
        let init = init_segment(&[TrackInit {
            id: 1,
            timescale: 1000,
            entry: SampleEntry::Audio {
                fourcc: *b"mp4a",
                channels: 2,
                sample_rate: 48000,
                config: esds(&[0x11, 0x90]),
            },
        }]);
        let top = children(&init);
        assert_eq!(top.iter().map(|(k, _)| *k).collect::<Vec<_>>(), vec![*b"ftyp", *b"moov"]);
        let moov: Vec<[u8; 4]> = children(top[1].1).into_iter().map(|(k, _)| k).collect();
        assert_eq!(moov, vec![*b"mvhd", *b"trak", *b"mvex"]);
    }
}
