//! 把 WebKit 解不了的音轨（DTS、TrueHD、MP3 等）用 ffmpeg 转成 AAC，供 HLS 转封装（[`crate::hls`]）用。
//!
//! 只转音频，视频照旧原样搬运。ffmpeg 是外部程序：服务端镜像自带一个只含音频解码的精简构建，
//! 其他环境从 `ANINEST_FFMPEG` 或 PATH 里找，找不到就不转（桌面版照旧转到 mpv）。
//!
//! 输出的 AAC 帧落在固定的格子上：第 j 帧对应源音轨的 `[j × 1024, (j + 1) × 1024)` 个采样。
//! 所以每个分片要哪几帧只取决于分片的时间范围，与转码从哪里开始无关：
//! 顺序播放时一个 ffmpeg 进程从头转到尾；拖到还没转到的位置时，杀掉它，从那一帧重新起一个
//! （Jellyfin 拖动时也是重启 ffmpeg）。重启处编码器状态不连续，只在拖动的那一下出现，听不出来。
//!
//! ffmpeg 的 AAC 编码器有 1024 个采样的起始延迟：第 0 个包解出来是静音，第 i + 1 个包解出来才是
//! 从起点算的第 i 帧。所以每个进程的第 0 个包丢掉。
//!
//! 转码比播放快得多，不让它一口气转完：转出的部分超出播放页要过的位置几分钟就停下不读，
//! ffmpeg 写不进管道自然停住，不占 CPU；播放页接着要后面的分片时再继续。
//! 停住后很久没有请求（播放页关了，或暂停了很久）就结束进程，之后再来请求时从那一帧重新起。

use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// 每个 AAC 帧的采样数
pub const FRAME_SAMPLES: u64 = 1024;
/// 请求的位置在已转出的范围之后这么多秒以内：等它转到，不重启
const LOOKAHEAD_SECS: u64 = 30;
/// 等转码的时限，要短于 HLS 请求的时限
const WAIT: Duration = Duration::from_secs(50);
/// 转出的部分最多超出已请求的位置这么多秒
const AHEAD_SECS: u64 = 180;
/// 停住等请求时，这么久没有请求就结束进程
const IDLE: Duration = Duration::from_secs(600);

/// ffmpeg 的位置：`ANINEST_FFMPEG`，否则在 PATH 里找。结果在进程内只查一次
pub fn ffmpeg() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            if let Some(p) = std::env::var_os("ANINEST_FFMPEG").filter(|p| !p.is_empty()) {
                let p = PathBuf::from(p);
                return p.is_file().then_some(p);
            }
            let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
            std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
        })
        .as_deref()
}

/// 转码输出的格式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Output {
    pub sample_rate: u32,
    pub channels: u16,
}

impl Output {
    /// 按源音轨定输出：采样率归到 48 kHz（44.1 kHz 一族保持 44.1），声道最多 5.1
    pub fn for_source(sample_rate: f64, channels: u64) -> Self {
        let rate = sample_rate.round() as u64;
        Output {
            sample_rate: if rate > 0 && rate.is_multiple_of(11_025) { 44_100 } else { 48_000 },
            channels: match channels {
                1 => 1,
                c if c >= 6 => 6,
                _ => 2,
            },
        }
    }

    /// AAC-LC 的 AudioSpecificConfig
    pub fn asc(&self) -> Vec<u8> {
        let index: u16 = if self.sample_rate == 44_100 { 4 } else { 3 };
        ((2u16 << 11) | (index << 7) | (self.channels << 3)).to_be_bytes().to_vec()
    }

    fn bitrate(&self) -> &'static str {
        match self.channels {
            1 => "96k",
            2 => "192k",
            _ => "384k",
        }
    }
}

#[derive(Debug)]
pub enum Error {
    /// 等待期间转码被别的请求改到了别处（用户又拖动了，或另一处在看同一集的别的位置），
    /// 或转码中途停了：这个请求作废，客户端重试即可
    Retry,
    Failed(String),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Failed(e.to_string())
    }
}

/// 一个 ffmpeg 进程转出的连续一段
struct Job {
    /// 第一帧在格子上的序号
    start: u64,
    child: Child,
    buf: Arc<Buffer>,
}

impl Drop for Job {
    fn drop(&mut self) {
        // 读取线程可能正停着等请求：叫醒它退出
        self.buf.state.lock().unwrap_or_else(|e| e.into_inner()).cancelled = true;
        self.buf.ready.notify_all();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Buffer {
    state: Mutex<Frames>,
    ready: Condvar,
}

struct Frames {
    /// 帧数据依次写在临时文件里（一部电影的音轨有几百 MB，不放内存）
    file: std::fs::File,
    /// 各帧结束处的偏移
    ends: Vec<u64>,
    /// 不会再有新的帧（转完、出错或被停掉）
    done: bool,
    /// 因为很久没有请求而停掉的：已有的帧还能用，但后面不是音轨的结尾
    stopped: bool,
    /// 这个进程已被丢弃
    cancelled: bool,
    /// 请求要到的帧数（从这个进程的第一帧算起）；转出的部分超出它太多就停下等
    wanted: u64,
    last_request: Instant,
}

/// 一条音轨的转码器。随转封装计划一起缓存，丢弃时结束 ffmpeg 并删掉临时文件
pub struct Transcoder {
    ffmpeg: PathBuf,
    source: PathBuf,
    /// 音轨在文件的音轨里排第几（ffmpeg 的 `0:a:N`）
    audio_index: usize,
    output: Output,
    /// 当前的转码进程与它的代次：每次重启加一，等待中的请求据此发现自己已作废
    job: Mutex<(u64, Option<Job>)>,
}

impl Transcoder {
    pub fn new(ffmpeg: &Path, source: &Path, audio_index: usize, output: Output) -> Self {
        Transcoder {
            ffmpeg: ffmpeg.to_path_buf(),
            source: source.to_path_buf(),
            audio_index,
            output,
            job: Mutex::new((0, None)),
        }
    }

    pub fn output(&self) -> Output {
        self.output
    }

    /// 格子上第 `[from, to)` 帧的数据（不带 ADTS 头）；`to` 为空表示到音轨结束。
    /// 还没转到时等待；音轨比要的短时返回已有的部分
    pub fn frames(&self, from: u64, to: Option<u64>) -> Result<Vec<Vec<u8>>, Error> {
        let (generation, start, buf) = self.job_for(from, to)?;
        let deadline = Instant::now() + WAIT;
        // 转码被别的请求改到别处（旧进程随之结束）时，这个请求作废，不能把半截数据当成音轨结尾
        let superseded = || self.job.lock().unwrap_or_else(|e| e.into_inner()).0 != generation;
        let mut st = buf.state.lock().unwrap_or_else(|e| e.into_inner());
        st.wanted = st.wanted.max(to.map_or(u64::MAX, |t| t.saturating_sub(start)));
        st.last_request = Instant::now();
        buf.ready.notify_all(); // 读取线程可能正停着等
        loop {
            let have = start + st.ends.len() as u64;
            let enough = to.is_some_and(|t| have >= t);
            if st.done || enough {
                // 先放开缓冲的锁再看代次：别处是先锁代次、再锁缓冲
                drop(st);
                if !enough && superseded() {
                    return Err(Error::Retry);
                }
                st = buf.state.lock().unwrap_or_else(|e| e.into_inner());
                break;
            }
            let left = deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(|| Error::Failed("音频转码超时".into()))?;
            let (guard, _) = buf.ready.wait_timeout(st, left.min(Duration::from_secs(1))).unwrap_or_else(|e| e.into_inner());
            drop(guard);
            if superseded() {
                return Err(Error::Retry);
            }
            st = buf.state.lock().unwrap_or_else(|e| e.into_inner());
        }
        let have = start + st.ends.len() as u64;
        if st.done && st.stopped && to.is_none_or(|t| have < t) {
            return Err(Error::Retry);
        }
        if st.done && st.ends.is_empty() {
            return Err(Error::Failed("ffmpeg 没有输出音频（可能不支持这种编码）".into()));
        }
        let end = to.map_or(have, |t| t.min(have));
        let mut out = Vec::new();
        if from >= end {
            return Ok(out);
        }
        let first = (from - start) as usize;
        let read = |st: &mut Frames, out: &mut Vec<Vec<u8>>| -> io::Result<()> {
            let mut at = if first == 0 { 0 } else { st.ends[first - 1] };
            st.file.seek(SeekFrom::Start(at))?;
            for i in first..(end - start) as usize {
                let mut data = vec![0u8; (st.ends[i] - at) as usize];
                st.file.read_exact(&mut data)?;
                at = st.ends[i];
                out.push(data);
            }
            Ok(())
        };
        let res = read(&mut st, &mut out);
        // 写入端按“当前位置在文件末尾”追加：不论读成没读成，都把位置放回去
        st.file.seek(SeekFrom::End(0))?;
        res?;
        Ok(out)
    }

    /// 能给出第 `[from, to)` 帧的转码进程：现有的进程已经转到或很快转到那里就用它，否则从 `from` 重启
    fn job_for(&self, from: u64, to: Option<u64>) -> Result<(u64, u64, Arc<Buffer>), Error> {
        let mut slot = self.job.lock().unwrap_or_else(|e| e.into_inner());
        let generation = slot.0;
        if let Some(job) = slot.1.as_mut() {
            // 读完了输出不等于转到了结尾：ffmpeg 中途被杀或出错退出时，后面还得重新转
            let exited_ok = job.child.try_wait().ok().flatten().is_some_and(|s| s.success());
            let st = job.buf.state.lock().unwrap_or_else(|e| e.into_inner());
            let have = job.start + st.ends.len() as u64;
            let lookahead = LOOKAHEAD_SECS * u64::from(self.output.sample_rate) / FRAME_SAMPLES;
            let covered = to.is_some_and(|t| t <= have);
            // 转到了音轨结尾：它之后的位置就是音轨末尾之后，不必重启
            let ended = st.done && !st.stopped && exited_ok;
            let soon = !st.done && from <= have + lookahead;
            if from >= job.start && (covered || ended || soon) {
                let buf = job.buf.clone();
                drop(st);
                return Ok((generation, job.start, buf));
            }
        }
        slot.1 = None; // 先结束旧进程
        let job = self.spawn(from)?;
        let res = (slot.0 + 1, job.start, job.buf.clone());
        *slot = (slot.0 + 1, Some(job));
        Ok(res)
    }

    fn spawn(&self, start: u64) -> Result<Job, Error> {
        let mut cmd = Command::new(&self.ffmpeg);
        // 格子按 MKV 里的绝对时间排（分片的视频时间也是）。ffmpeg 默认把时间戳减去文件最早的时间戳、
        // -ss 也从那里算，文件不从 0 开始时就会错开；所以保留原始时间戳（-copyts），-ss 按绝对时间（-seek_timestamp）
        cmd.args(["-nostdin", "-v", "error", "-copyts"]);
        if start > 0 {
            let secs = (start * FRAME_SAMPLES) as f64 / f64::from(self.output.sample_rate);
            // 只让 ffmpeg 跳到附近的包，不让它自己精确裁剪（配合 -copyts 时它会把起点再算一遍）：
            // 多出来的开头由下面的 aresample 按 first_pts 裁掉
            cmd.args(["-seek_timestamp", "1", "-noaccurate_seek", "-ss", &format!("{secs:.6}")]);
        }
        cmd.arg("-i").arg(&self.source);
        cmd.args(["-map", &format!("0:a:{}", self.audio_index), "-vn", "-sn", "-dn"]);
        // 先重采样到输出采样率（使输入流时间基与输出一致），再按输出网格的 first_pts 补齐或裁掉开头、补齐中间缺口，
        // 避免源采样率与输出采样率不同时（如 96k/22.05k/32k）first_pts 按源时间基解释导致音画不同步
        cmd.args([
            "-af",
            &aresample_filter(self.output.sample_rate, start),
        ]);
        cmd.args(["-ac", &self.output.channels.to_string(), "-ar", &self.output.sample_rate.to_string()]);
        cmd.args(["-c:a", "aac", "-b:a", self.output.bitrate(), "-f", "adts", "pipe:1"]);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().map_err(|e| Error::Failed(format!("无法启动 ffmpeg：{e}")))?;
        let stdout = child.stdout.take().ok_or_else(|| Error::Failed("拿不到 ffmpeg 的输出".into()))?;
        let stderr = child.stderr.take();
        let stderr_tail = Arc::new(Mutex::new(Vec::<u8>::new()));
        if let Some(mut err_pipe) = stderr {
            let tail = stderr_tail.clone();
            let _ = std::thread::Builder::new().name("audio-transcode-stderr".into()).spawn(move || {
                const MAX_STDERR: usize = 4096;
                let mut buf = [0u8; 1024];
                while let Ok(n) = err_pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let mut guard = tail.lock().unwrap_or_else(|e| e.into_inner());
                    guard.extend_from_slice(&buf[..n]);
                    if guard.len() > MAX_STDERR {
                        let drop_n = guard.len() - MAX_STDERR;
                        guard.drain(..drop_n);
                    }
                }
            });
        }
        let buf = Arc::new(Buffer {
            state: Mutex::new(Frames {
                file: tempfile::tempfile()?,
                ends: Vec::new(),
                done: false,
                stopped: false,
                cancelled: false,
                wanted: 0,
                last_request: Instant::now(),
            }),
            ready: Condvar::new(),
        });
        let sink = buf.clone();
        let ahead = AHEAD_SECS * u64::from(self.output.sample_rate) / FRAME_SAMPLES;
        let source_display = self.source.display().to_string();
        std::thread::Builder::new()
            .name("audio-transcode".into())
            .spawn(move || {
                let failed = collect(stdout, &sink, ahead, IDLE)
                    .inspect_err(|e| tracing::warn!(error = %e, "读取 ffmpeg 输出失败"))
                    .is_err();
                let mut st = sink.state.lock().unwrap_or_else(|e| e.into_inner());
                let empty = st.ends.is_empty();
                let cancelled = st.cancelled;
                st.done = true;
                // 出错时已有的帧还能用，但后面不是音轨的结尾：之后的请求从那里重新转
                st.stopped |= failed;
                drop(st);
                if (failed || empty) && !cancelled {
                    let msg = String::from_utf8_lossy(&stderr_tail.lock().unwrap_or_else(|e| e.into_inner()))
                        .trim()
                        .to_owned();
                    if !msg.is_empty() {
                        tracing::warn!(source = %source_display, stderr = %msg, "ffmpeg 音频转码异常");
                    }
                }
                sink.ready.notify_all();
            })
            .map_err(|e| Error::Failed(format!("无法启动转码线程：{e}")))?;
        Ok(Job { start, child, buf })
    }
}

/// 构造两段式 aresample 滤镜：先统一采样率与时间基，再按输出网格对齐 first_pts
fn aresample_filter(sample_rate: u32, start: u64) -> String {
    format!("aresample={sample_rate},aresample=async=1:first_pts={}", start * FRAME_SAMPLES)
}

/// 读 ffmpeg 输出的 ADTS 流，拆成帧写进缓冲。第 0 个包（编码器的起始延迟）丢掉。
/// 转出的帧超出请求要到的位置 `ahead` 帧时停下不读（ffmpeg 随之停住），等请求跟上来；
/// 停着超过 `idle` 没有请求就返回（放开管道，ffmpeg 随之退出）
fn collect(mut src: impl Read, sink: &Buffer, ahead: u64, idle: Duration) -> io::Result<()> {
    let mut pending: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 64 << 10];
    let mut index = 0u64;
    loop {
        let n = src.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        pending.extend_from_slice(&chunk[..n]);
        let mut at = 0;
        let mut frames: Vec<&[u8]> = Vec::new();
        while let Some((header, len)) = adts_frame(&pending[at..]) {
            if pending.len() - at < len {
                break;
            }
            if index > 0 {
                frames.push(&pending[at + header..at + len]);
            }
            index += 1;
            at += len;
        }
        if !frames.is_empty() {
            let mut st = sink.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut end = st.ends.last().copied().unwrap_or(0);
            for f in frames {
                st.file.write_all(f)?;
                end += f.len() as u64;
                st.ends.push(end);
            }
            drop(st);
            sink.ready.notify_all();
        }
        pending.drain(..at);
        let mut st = sink.state.lock().unwrap_or_else(|e| e.into_inner());
        while !st.cancelled && st.ends.len() as u64 > st.wanted.saturating_add(ahead) {
            if st.last_request.elapsed() > idle {
                st.stopped = true;
                return Ok(());
            }
            st = sink.ready.wait_timeout(st, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
        }
        if st.cancelled {
            return Ok(());
        }
        drop(st);
        if pending.len() > 1 << 20 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "ffmpeg 的输出不是 ADTS"));
        }
    }
}

/// ADTS 帧头：（头的长度, 整帧长度）。数据不够一个头或不是同步字时返回 None
fn adts_frame(d: &[u8]) -> Option<(usize, usize)> {
    if d.len() < 7 || d[0] != 0xFF || d[1] & 0xF6 != 0xF0 {
        return None;
    }
    let header = if d[1] & 1 == 1 { 7 } else { 9 };
    let len = (usize::from(d[3] & 0x03) << 11) | (usize::from(d[4]) << 3) | usize::from(d[5] >> 5);
    (len >= header).then_some((header, len))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adts(payload: &[u8]) -> Vec<u8> {
        let len = payload.len() + 7;
        let mut f = vec![
            0xFF,
            0xF1,
            0x4C,
            0x80 | (len >> 11) as u8,
            (len >> 3) as u8,
            ((len & 7) << 5) as u8 | 0x1F,
            0xFC,
        ];
        f.extend_from_slice(payload);
        f
    }

    /// 一次只给几个字节的读取端：帧会跨多次读取
    struct Trickle<'a>(&'a [u8]);
    impl Read for Trickle<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.0.len().min(5).min(buf.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    fn buffer() -> Buffer {
        Buffer {
            state: Mutex::new(Frames {
                file: tempfile::tempfile().expect("tmp"),
                ends: Vec::new(),
                done: false,
                stopped: false,
                cancelled: false,
                wanted: 0,
                last_request: Instant::now(),
            }),
            ready: Condvar::new(),
        }
    }

    /// 转出的帧超出请求的位置就停下，请求跟上来再继续；停着没人要就结束
    #[test]
    fn pauses_ahead_of_requests_and_stops_when_idle() {
        let mut stream = adts(b"priming");
        for i in 0..40u8 {
            stream.extend(adts(&[i; 3]));
        }
        let buf = Arc::new(buffer());
        let sink = buf.clone();
        let reader = std::thread::spawn(move || {
            // 泄漏一份数据换取 'static 的读取端，测试里无所谓
            let data: &'static [u8] = Box::leak(stream.into_boxed_slice());
            collect(Trickle(data), &sink, 2, Duration::from_millis(300)).expect("collect");
        });
        let count = |buf: &Buffer| buf.state.lock().expect("lock").ends.len();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(count(&buf), 3, "超出请求位置 2 帧后停下");
        {
            let mut st = buf.state.lock().expect("lock");
            st.wanted = 10;
            st.last_request = Instant::now();
        }
        buf.ready.notify_all();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(count(&buf), 13, "请求跟上来后继续，到下一个上限为止");
        reader.join().expect("join");
        let st = buf.state.lock().expect("lock");
        assert!(st.stopped, "一直没有请求：停掉");
        assert_eq!(st.ends.len(), 13);
    }

    #[test]
    fn splits_adts_and_drops_priming_packet() {
        let stream: Vec<u8> = [adts(b"priming"), adts(b"first"), adts(b"second!")].concat();
        let buf = buffer();
        collect(Trickle(&stream), &buf, u64::MAX, IDLE).expect("collect");
        let mut st = buf.state.lock().expect("lock");
        assert_eq!(st.ends, vec![5, 12]);
        let mut all = String::new();
        st.file.seek(SeekFrom::Start(0)).expect("seek");
        st.file.read_to_string(&mut all).expect("read");
        assert_eq!(all, "firstsecond!");
    }

    #[test]
    fn output_formats() {
        assert_eq!(
            Output::for_source(48_000.0, 8),
            Output {
                sample_rate: 48_000,
                channels: 6
            }
        );
        assert_eq!(
            Output::for_source(22_050.0, 2),
            Output {
                sample_rate: 44_100,
                channels: 2
            }
        );
        assert_eq!(Output::for_source(96_000.0, 1).channels, 1);
        assert_eq!(Output::for_source(0.0, 3).channels, 2);
        // LC、48 kHz、5.1
        assert_eq!(Output::for_source(48_000.0, 6).asc(), vec![0x11, 0xB0]);
        assert_eq!(Output::for_source(44_100.0, 2).asc(), vec![0x12, 0x10]);
    }

    #[test]
    fn aresample_filter_resamples_before_first_pts() {
        assert_eq!(aresample_filter(48_000, 0), "aresample=48000,aresample=async=1:first_pts=0");
        assert_eq!(aresample_filter(48_000, 469), "aresample=48000,aresample=async=1:first_pts=480256");
        assert_eq!(aresample_filter(44_100, 431), "aresample=44100,aresample=async=1:first_pts=441344");
    }

    #[test]
    fn transcode_mismatched_sample_rate_seek_alignment() {
        let Some(bin) = ffmpeg() else {
            return;
        };
        let dir = tempfile::tempdir().expect("tempdir");
        for (src_rate, out_rate) in [(96_000u32, 48_000u32), (22_050, 44_100), (48_000, 48_000)] {
            let path = dir.path().join(format!("sine_{src_rate}.mkv"));
            let ok = Command::new(bin)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("sine=frequency=440:sample_rate={src_rate}:duration=12"),
                    "-c:a",
                    "flac",
                    "-y",
                ])
                .arg(&path)
                .status()
                .expect("gen")
                .success();
            assert!(ok, "generate {src_rate} Hz fixture");
            let out = Output::for_source(f64::from(src_rate), 1);
            assert_eq!(out.sample_rate, out_rate);
            let tc = Transcoder::new(bin, &path, 0, out);
            // 从第 10 秒开始转到结尾（应约 2 秒的帧数，不能因采样率不同多补几秒静音）
            let start = (10 * u64::from(out_rate)) / FRAME_SAMPLES;
            let frames = tc.frames(start, None).expect("frames from 10s");
            let expected = (2 * u64::from(out_rate)) / FRAME_SAMPLES;
            let got = frames.len() as u64;
            assert!(
                got.abs_diff(expected) <= 4,
                "src={src_rate} out={out_rate}: expected ~{expected} frames, got {got}"
            );
        }
    }
}
