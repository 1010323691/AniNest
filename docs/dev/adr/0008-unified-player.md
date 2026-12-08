# ADR 0008：三端统一用播放页，桌面版按条件改用 mpv

- 状态：已接受（2026-12-06），部分取代 [ADR 0004](0004-player.md)；2026-12-07 修订：内封字幕改为程序自己解析 MKV，不再使用 ffmpeg；macOS 的 MKV 改为转封装成 HLS 在播放页播；2026-12-09 修订：AC-3 / E-AC-3 音轨也转封装，DTS / TrueHD / MP3 等音轨用 ffmpeg 转成 AAC，Chromium 上解不了的音轨改用 hls.js 播转码后的 HLS（见文末各节「修订」）

## 背景

播放页（`src/features/library/web-player*.tsx`：选集、跳过片头片尾、ASS 字幕、宽屏 / 网页全屏 / 小窗）原先只有网页版在用，桌面版一律弹出 mpv 独立窗口（ADR 0004），同一套界面在 Windows 和 macOS 上用不到。

桌面版的 WebView 本身就能播放视频，和网页版缺的只是读取媒体文件和字幕的 HTTP 接口。Docker 镜像靠 axum 的 `/api/media/*` 提供，桌面版照搬即可。

## 决策

三端默认都用播放页。桌面版只在以下情况改用 mpv 独立窗口（判断在 `src/features/library/player-route.ts`）：

| 情况 | Windows | macOS | 原因 |
|---|---|---|---|
| 开了超分或插帧 | mpv | mpv | FSR 着色器和 RIFE 插帧都只能在 mpv 里运行，`<video>` 拿不到解码后、渲染前的帧 |
| MKV | 播放页 | 播放页（转封装成 HLS） | WKWebView（Safari 内核）不认 MKV 封装，由程序实时转封装成 HLS；WebView2（Chromium）直接播 |
| 其他非 MP4 / MOV 封装（AVI、TS 等） | 播放页 | mpv | WKWebView 不支持 |
| 播放页报解码失败或编码不支持 | mpv（自动转） | mpv（自动转） | 如没装 HEVC 扩展的 Windows；先保存进度，mpv 从同一位置接着播 |

实现：

- 媒体与字幕路由抽到 `src-tauri/src/media_http.rs`，服务端版挂在网页服务上（照旧经过访问控制），桌面版另起只监听 `127.0.0.1` 随机端口的媒体服务。路径前缀是每次启动随机生成的令牌，前端通过 `get_media_base` 命令取得地址。
- MKV 内封文字字幕（ASS / SSA / SRT / WebVTT）和字体附件由 `src-tauri/src/mkv.rs` 直接解析容器取出，三端共用，不依赖 ffmpeg。
- 播放页打开前先关掉 mpv，免得两边同时播放。播放页顶栏在桌面版可以拖动窗口，右侧放窗口按钮。

ADR 0004 里关于 mpv 会话的部分（JSON IPC、独立配置目录、进度保存、连播）不变，仍用于上表中走 mpv 的情况。

## 后果

- 播放页没有硬件解码开关：由 WebView 自行决定。「高级设置 → 播放」里的硬件解码只对 mpv 生效。
- 字幕选择各自记忆：播放页记在 localStorage，mpv 记在自己的配置目录。

## 待验证

- macOS：WKWebView 从 `tauri://localhost` 加载 `http://127.0.0.1` 的视频和字幕（WebKit 把回环地址视为安全来源）。如果被拦，改用 Tauri 自定义协议并自行实现 Range 分块。
- Windows：WebView2 页面（`http://tauri.localhost`）访问回环地址是否触发 Private Network Access 限制；只有音频编码不支持（如 FLAC、AC3）时 `<video>` 会不会报错。

## 修订（2026-12-07）：内封字幕不再用 ffmpeg

最初的实现在 Windows 安装包里带了一套 ffmpeg / ffprobe（BtbN 的 LGPL 共享库构建），Docker 镜像用 apt 装 ffmpeg。安装包因此从约 42 MB 涨到约 96 MB（解压后多出约 168 MB），而用到的只是“从 MKV 里取出字幕轨和字体附件”，不解码也不转码；同一个安装包里的 mpv 还静态链接了另一份 FFmpeg。

改为 `src-tauri/src/mkv.rs` 自己解析 Matroska：

- 只读轨道信息、附件和字幕轨的数据块；视频、音频块只读块头就跳过。读缓冲取 4 KB：跳过一个块后下一次读取会重新填满缓冲，缓冲越大被跳过的数据实际读进来的越多（64 KB 时常见压制几乎整片读入，4 KB 时约二成，测试 `scan_skips_most_video_data` 钉住这一点）。一次扫描取出全部文字字幕轨写进缓存。
- 支持 SimpleBlock / BlockGroup、未知大小的簇、zlib 与去头压缩（ContentCompression）、放在文件末尾靠 SeekHead 定位的附件；文件截断（下载中）时返回已读到的部分。
- 视频文件不可信：读进内存的元素都有大小上限，附件文件名照旧过滤；测试里逐字节篡改样例文件，确认不会 panic（release 配置是 `panic = "abort"`）。
- 选型时审过现成的库：`matroska-demuxer` 读不了附件，且会读入全部视频帧数据；`matroska`（tuffy）对文件内容用 `assert!`，畸形文件会让程序直接退出；`symphonia-format-mkv` 不处理压缩且要带上整个音频框架；`oxideav-mkv` 版本过早、体积大。`matroska-demuxer` 留作测试里的对照实现。
- 与 ffmpeg 抽出的结果逐字节比对过（ASS 一致，SRT 转成 WebVTT 后内容一致）。MP4 内的 `mov_text` 字幕不再支持（番剧里几乎没有）。

内封字幕缓存的文件名从按 ffmpeg 流序号的 `e<n>` 改为按 TrackNumber 的 `t<n>`，旧缓存不会被误用。

## 修订（2026-12-07）：macOS 的 MKV 转封装成 HLS，在播放页播

原先 macOS 上的 MKV 一律交给 mpv，因为 WKWebView 不认 MKV 封装（编码本身大多能解：实测 H.264（含 Hi10P）、HEVC 10bit、AV1 与 AAC、FLAC、Opus 放进 MP4 都能播）。改为由 `src-tauri/src/hls.rs` 把 MKV 实时转封装成 HLS（fMP4 分片），WKWebView 原生播 HLS：

- 只搬运帧、不解码，CPU 占用可以忽略。Jellyfin 对 Safari 也是这么做的（容器不兼容时只转封装成 HLS），区别是它用 ffmpeg，这里沿用 `mkv.rs` 自己解析。
- 分片按 Cues 里的视频关键帧切（目标 4 秒起，到下一个关键帧为止）。第 n 片就是文件里第 n 个分界关键帧的数据块到下一个分界关键帧之间的所有数据块，每一帧恰好落在一片里；拖动时只生成要看的那片，不用先扫整个文件。分界块的精确位置在用到时扫一遍所在的簇头找出来（不依赖 CueRelativePosition，簇不从关键帧开始也行）。
- MKV 只存显示时间。解码时间取本片显示时间排序后的序列，显示时间偏移可为负（trun 版本 1，CMAF 的做法），不必知道编码器的帧重排深度。音频每帧时长按编码算（AAC 1024、FLAC 读帧头、Opus 读 TOC），拆开 Xiph / EBML / 固定大小三种 lacing。
- 支持：视频 H.264（avc1）、HEVC（hvc1，参数集要在 CodecPrivate 里；`hev1` WebKit 不认）、AV1；音频 AAC、FLAC、Opus、AC-3、E-AC-3（后两种见下一节修订）。用默认音轨；它转不了时只换同语言的音轨，不会换成评论音轨或其他语言的配音；主音轨没标语言时也不换（这些情况交给 mpv）。其他（DTS、TrueHD、MP3、VP9，没有 Cues 的下载中文件）接口回 415，播放页报错误码 4，桌面版照旧自动转到 mpv。
- 判断用不用 HLS 在前端（`player-route.ts` 的 `remuxMkv`）：浏览器原生支持 HLS、不认 MKV，且不是 Chromium。所以网页版在 Safari / iPhone 上也走这条路；Windows（WebView2）与 Chrome 仍直接读原文件。
- 验证：ffmpeg 生成的 H.264 / Hi10P / HEVC 10bit × AAC / FLAC / Opus 样片，转出的流逐帧解码哈希与原文件一致，包数一致；在 WKWebView 里跨分片连续播放无丢帧，拖动后的画面与原片同一时刻一致；簇不从关键帧开始的文件每片都以关键帧开头。

已知限制：多音轨时只能用选中的那一条（播放页还没有切音轨）；没有 Cues 的文件（下载中、少数封装器）不能转。

## 修订（2026-12-09）：AC-3 / E-AC-3 音轨也转封装

iPad 上个别片子报“浏览器无法播放”，服务端日志是 `音频编码 A_EAC3 不支持`（国漫 WEB-DL 常见：E-AC-3 主音轨，另带没标语言的 AAC 音轨，所以也没换轨）。

- WebKit 自带杜比解码，AC-3 / E-AC-3 原样放进 fMP4 就能播，不用转码。Jellyfin 对 Safari 也是直接复制这两种音轨（jellyfin-web 的 `browserDeviceProfile` 探测后把 `ac3`、`eac3` 列进 fMP4 HLS 可直通的编码），只有 Chromium、Firefox 才转成 AAC。
- MKV 里这两种编码没有 CodecPrivate：建计划时读音轨的第一帧（`mkv::first_frame`，只找开头两个簇），从帧头生成 `dac3` / `dec3`（ETSI TS 102 366 附录 F，取法与 FFmpeg 的 movenc 一致）。每帧时长：AC-3 固定 1536 个采样，E-AC-3 按帧头里的块数算。减半采样率（fscod 3）不支持。
- 验证：ffmpeg 编的 AC-3 / E-AC-3 × 2.0 / 5.1 样片，转出的音频包与原文件逐字节一致，`dac3` / `dec3` 与 ffmpeg 封装 MP4 写出的相同；出问题的真实文件（HEVC 10bit + E-AC-3 2.0）转出后用 AVFoundation（与 WKWebView、Safari 同一套解码）试播和拖动正常。

## 修订（2026-12-09）：DTS、TrueHD、MP3 等音轨用 ffmpeg 转成 AAC

WebKit 解不了 DTS 和 TrueHD；MP3 它能解，但放在 fMP4 分片的 HLS 里不出声（Jellyfin 的结论相同：jellyfin-web #5419 之后 MP3 不再放进 fMP4，一律转码）。这三种只能转码，做法与 Jellyfin 一致：视频照搬，只把音频转成 AAC。

- 解码器没有可用的纯 Rust 实现（symphonia 不支持 DTS、TrueHD），用 ffmpeg 外部程序（`src-tauri/src/audio_transcode.rs`）。Docker 镜像里带一个精简构建：只有 MKV 解封装、音频解码和 AAC 编码，没有任何视频编解码，几 MB，LGPL；2026-12-07 去掉的是 apt 装的完整 ffmpeg（一百多 MB），不是一回事。桌面版不带：找不到 ffmpeg（`ANINEST_FFMPEG` 或 PATH）时照旧报 415、转到 mpv，mpv 播的是原始音轨，比转码好。
- 只有“没有能原样搬运的音轨”时才转码，转的是主音轨。除了这三种，Vorbis、PCM、ALAC 以及原样搬运时头信息不对的音轨也走这条路。
- 分片是按需生成的，而 AAC 编码器有状态，不能每片各转各的（片与片之间会有缝）。做法：转码输出落在固定的格子上，第 j 帧对应源音轨第 `j × 1024` 个采样起的一帧，分片要哪几帧只由它的时间范围决定。一个 ffmpeg 进程从头转到尾，输出（ADTS）拆成帧存进临时文件；请求的位置在已转出的范围之后 30 秒以内就等它转到，否则（拖动）杀掉进程，从那一帧用 `-ss` 重新起一个。Jellyfin 拖动时同样是重启 ffmpeg。
- ffmpeg 的 AAC 编码器有 1024 个采样的起始延迟，每个进程的第 0 个包丢掉后正好对上格子。`aresample=async=1:first_pts=0` 补齐音轨开头的空白与中间的缺口，保证不漂移。
- 输出：采样率 48 kHz（44.1 kHz 一族保持 44.1），声道最多 5.1，码率 96k / 192k / 384k（单声道 / 立体声 / 5.1）。
- 验证：ffmpeg 编的 DTS（2.0、5.1）、TrueHD、MP3 样片，顺序生成时解码结果与源逐采样对齐（偏移 0）；倒序生成（每片都重启转码）时偏差 16–24 个采样（不到 0.5 毫秒，来自 MKV 毫秒精度的时间戳）；AVFoundation 试播与拖动正常。本机（Apple 芯片）转码速度在 100 倍速以上。

- 节流：转码比播放快得多，不让它一口气转完。转出的部分超出播放页请求过的位置 3 分钟就停下不读管道，ffmpeg 写不进去自然停住、不占 CPU，请求跟上来再继续；停着超过 10 分钟没有请求（播放页关了或暂停很久）就结束进程，之后再来请求时从那一帧重新起。

已知限制：多音轨时只转主音轨。

## 修订（2026-12-09）：Chromium 上音轨解不了时，改用 hls.js 播转码后的 HLS

Chrome / Edge 直接读 MKV 原文件，主音轨是 DTS、TrueHD、AC-3、E-AC-3 时有画面没声音，而且不报错，播放页无从察觉。

- 播放页打开 MKV 前先问服务器主音轨是什么（`media_audio` 命令：Matroska CodecID，加上服务器有没有 ffmpeg）。浏览器直接读能出声的（AAC、FLAC、Opus、Vorbis、MP3、PCM；杜比的两种按 `canPlayType` 的回答，Windows 上的 Edge 能解）照旧读原文件。
- 解不了、服务器又能转码时，走 `/api/media/{id}/hls-aac/…`：和给 WebKit 的 HLS 是同一套转封装，只是杜比音轨不再原样搬运，也转成 AAC（`hls::Target::Mse`）。Chromium 没有原生 HLS，用 hls.js（MSE）播；用的是精简构建，按需加载，用不到时不下载。Jellyfin 的网页端同样是 hls.js 加“视频照搬、音频转 AAC”。
- hls.js 播不了（如文件没有 Cues 转不了）时退回读原文件：有画面、没声音，与改动前一样。问不到音轨信息（桌面远程模式连着旧版服务器）也照旧读原文件。
- 桌面本地版不走这条路：播不了时转到 mpv，mpv 播的是原始音轨。桌面远程模式（WebView2 连 Docker 服务端）走这条路，本机媒体代理加了对应的转发。
- 验证：本机起服务端，在 Chromium 里实测 DTS 5.1、TrueHD、AC-3 5.1 三种样片都经 hls.js 播放，音频有解码输出，拖动后继续播放；MP3 的样片照旧直接读原文件。

已知限制（不再优化）：iPhone Safari 上长按 2× 倍速，切换瞬间画面会停 250–470ms。这是 WebKit 的平台问题（[Bug 163433](https://bugs.webkit.org/show_bug.cgi?id=163433)，2016 年至今未修），只要视频带声音在播，改 `playbackRate` 就会让音频重新对齐、画面跟着停。2026-12 真机实测：原生 HLS、MP4 直连、hls.js（ManagedMediaSource）都一样；切换时临时静音、关保音调也没用；只有从开播起就静音才不卡。西瓜播放器、ArtPlayer 的长按倍速同样只是改 `playbackRate`。唯一可能绕开的「视频静音 + 独立音频元素」要下两份流并自己维持音画同步，代价过高，决定不做。
