# 播放插帧（VFI）开发目标

> 当前状态：桌面本地模式已实现 mpv + 2× RIFE，Windows 使用 Vulkan，Apple 芯片 macOS 15+ 使用 CoreML。组件按需安装，见[发版指南](../release.md#插帧组件不进安装包)。下文保留初期方案与阶段目标，其他方案及性能目标不代表已交付或已实测。

## 1. 结论

- **不押单一引擎，按显卡和系统分流。** 界面只给三档：「关闭 / 防顿挫 / 运动补偿 2×」，另有一个默认折叠在高级设置里的「引擎：自动 / 指定」。
- **首版优先用 mpv 已内置、不增加安装包体积的硬件插帧滤镜**：AMD 用 `amf_frc`，NVIDIA 用 FFmpeg 的 `fruc_vulkan`，macOS 用系统自带的 VideoToolbox 低延迟插帧。
- **没有硬件插帧的机器**回退到 VapourSynth + MVTools（CPU 运动补偿），再不行就只开防顿挫或保持原始帧率。
- **AI 插帧（RIFE）只做可选增强包、按需下载，不进主安装包。** Apple Silicon 上实测 CoreML 可以实时跑 RIFE，已改为与 Windows 同样走插帧组件（见第 7 节「Mac 端落地」）。
- **先解决 macOS 随包分发 mpv**，否则 Mac 端的任何插帧方案都无法保证可用。

## 2. 背景与目标

- 播放器是随应用分发的独立 mpv 进程，通过 JSON IPC 控制，使用独立配置目录（`src-tauri/src/player/`，ADR 0004）。
- 典型内容为 1080p、23.976 fps 的番剧。目标是播放时**实时**插到 2×（47.952 fps）。60 Hz 精确输出和跟随刷新率留给后续通过实测的后端再开放。
- 目标硬件：Apple Silicon Mac；Windows 上 NVIDIA、AMD、Intel 三家显卡都要覆盖。
- 现状：
  - Windows 安装包随附 shinchiro 构建的 mpv（`scripts/mpv-windows.json`，20261204 版，比 mpv 0.42 新）。
  - macOS 由用户自行安装 mpv.app（`THIRD_PARTY_NOTICES.md`、`docs/dev/release.md`）。
  - 启动参数里 `--hwdec=auto-safe`，目前没有任何插帧相关参数。

### 非目标

- 离线转码或导出插帧视频（以后可做成单独功能）。
- 4K 实时插帧。
- 超分（Anime4K 等）。它可以和插帧叠加，但另行设计，开关独立。

## 3. 方案选型

| 平台 / 显卡 | 首选 | 备选 | 不采用 |
|---|---|---|---|
| Windows · AMD | mpv 0.42 原生 `amf_frc`（AMD 驱动自带硬件运动补偿，固定 2×） | VS + MVTools | — |
| Windows · NVIDIA（Ampere / RTX 30 及以上） | FFmpeg 9.1 的 `fruc_vulkan`（LGPL，用驱动的 `VK_NV_optical_flow`），经 `vf=lavfi` 接入 | VS + MVTools；增强包 RIFE TensorRT（RTX 2060 起） | NVIDIA NvOFFRUC：SDK 许可禁止与开源许可组合，`NvFRUC.dll` 为闭源 |
| Windows · Intel | VS + RIFE ncnn Vulkan | OpenVINO；MVTools | — |
| macOS 26+ · Apple Silicon | 系统 `VTLowLatencyFrameInterpolationConfiguration`，需自写薄桥接滤镜 | VS + MVTools；原生 `rife-metal`（Apache-2.0）待评估 | RIFE ncnn（MoltenVK 太慢）；后改为 CoreML 实时 RIFE，见第 7 节 |
| 两端通用 | 防顿挫：`--video-sync=display-resample --interpolation --tscale=oversample` | — | `minterpolate`（1080p 约 0.1–2 fps）、GMFSS（RTX 4090 上约 14 fps）、Anime4K（只做超分） |

### 3.1 关键事实

**mpv 内置 `--interpolation`**
- 它沿时间轴混合邻帧，**不做运动补偿**（mpv 维护者在 [mpv#10482](https://github.com/mpv-player/mpv/issues/10482) 中说明）。作用只是缓解 24p 放在 60 Hz 上的节奏不匀。
- 它要求 `--video-sync=display-*`，否则会被静默关闭。
- 界面上只能叫「防顿挫」，不能当插帧宣传。

**`amf_frc`**
- 2025-12-15 合入 mpv，在 v0.42.0 里，不在 v0.41.0 里。
- 只接受 D3D11 输入，需配合 `--hwdec=d3d11va --d3d11va-zero-copy`；固定 2×。
- AMF 运行时随 AMD 驱动提供，SDK 为 MIT。FFmpeg 9.0 另有同功能的 `frc_amf`。
- 支持的显卡型号和性能数据均**未查到**。
- 来源：[vf.rst](https://github.com/mpv-player/mpv/blob/v0.42.0/DOCS/man/vf.rst)、[AMF_FRC_API.md](https://github.com/GPUOpen-LibrariesAndSDKs/AMF/blob/master/amf/doc/AMF_FRC_API.md)。

**`fruc_vulkan`**
- 用 NVIDIA 光流硬件计算双向光流，再由 FFmpeg 自己的算法合成；可指定任意目标帧率，许可证 LGPL-2.1。
- Vulkan 光流接口要求 Ampere 及以上。
- mpv 已合入 Vulkan 设备支持（[mpv#18426](https://github.com/mpv-player/mpv/pull/18426)），但能否经 `vf=lavfi` 在 mpv 里跑通**未查到验证案例**，是本方案最大的不确定点。
- NVIDIA 公布的 NvOFFRUC 参考数据（1080p，每生成一帧）：RTX 3090 Ti 9.23 ms，RTX 4090 4.41 ms。这组数据不能直接套到 FFmpeg 滤镜上。
- 来源：[vf_fruc_vulkan.c](https://github.com/FFmpeg/FFmpeg/blob/n9.1/libavfilter/vf_fruc_vulkan.c)、[NVOFA 应用说明](https://docs.nvidia.com/video-technologies/optical-flow-sdk/nvofa-application-note/index.html)。

**VideoToolbox**
- `VTFrameRateConversionConfiguration`（macOS 15.4+）面向剪辑，Apple 注明可能不适合实时。
- `VTLowLatencyFrameInterpolationConfiguration`（macOS 26+）面向实时：只看前一帧和当前帧，可插 2^x−1 帧。
- 分辨率上限：
  - macOS 26.2 上单次最多 921,600 像素（1280×720），1080p 需切条处理（[chiaki-ng-framegen](https://github.com/paulofpaiva/chiaki-ng-framegen)）。
  - macOS 27 上已有项目实测 1080p 每生成一帧约 9 ms（M5 Pro，[MacFrameGen](https://github.com/KyleCurtisBiz/MacFrameGen)）。
- **没有任何 mpv / FFmpeg / VapourSynth 接入**，FFmpeg 的 VT 滤镜目前只有 `scale_vt`、`transpose_vt`。
- 该接口是系统组件，不用打包，与 GPL 无冲突。

**VapourSynth + MVTools**
- mpv 用 `vf=vapoursynth=<脚本.vpy>` 接入，脚本拿到 `video_in`、`container_fps`、`display_fps`。
- 2026-04 起 mpv 运行时动态加载 VSScript（[75b2ccf](https://github.com/mpv-player/mpv/commit/75b2ccfeb1ce4ed5a40ac9860fa74f3d1265e13f)），可用 `VSSCRIPT_PATH` 指定位置。
- 限制：手册标注「仅限专家」；每次 seek 都会重载脚本；只能访问有限的帧窗口；需要拷回式硬解（`auto-copy-safe`）。
- 第三方在 M2 上实测 MVTools 1080p 达 91 fps，实时门槛约 55 fps；4K 达不到实时（[ButterEye PLATFORMS.md](https://github.com/MiguelCarino/ButterEye/blob/main/docs/PLATFORMS.md)，单机 alpha 项目，只作参考）。
- Windows 包：VapourSynth R82 portable 约 30 MiB，另需 Python embeddable。

**RIFE（增强包）**

| 硬件 | 方式 | 1080p 帧率 | 来源 |
|---|---|---|---|
| RTX 3050 | RIFE 4.6 | ncnn 30.7 / vs-mlrt TRT 34.4 / vs-rife TRT 41.9 fps | [vs-rife#19](https://github.com/HolyWu/vs-rife/discussions/19) |
| RTX 3070 | RIFE 4.6，2× | ncnn 64.1 / TRT 94.6 fps | [enhancr](https://github.com/mafiosnik777/enhancr) |
| RX 9060 XT | RIFE 4.26 DirectML，2× | 含上传和读回约 27.7 次推理/秒 | [video2x-optimized](https://github.com/exiletium/video2x-optimized) |
| Apple M2 | ncnn 经 MoltenVK | 8.5–9.8 fps | ButterEye |

- TensorRT 每遇到一种新分辨率，首次要先生成引擎，耗时 1–10 分钟。
- 相关库超过 1 GB（vs-mlrt 完整包约 2.49 GiB）。
- 许可证：Practical-RIFE 及其官方模型为 MIT，vs-mlrt 为 GPL-3.0；TensorRT 的再分发条款要单独核对。

## 4. 分阶段目标

### 阶段 0：能力验证（不改代码）

1. 在 Windows 随包 mpv 上运行 `mpv.exe --vf=help`，确认是否带 `amf_frc`、`vapoursynth`、`lavfi`。
2. 在 RTX 30 及以上显卡上试 `--vo=gpu-next --gpu-api=vulkan --hwdec=vulkan --vf=lavfi=[fruc_vulkan=...]`，记录能否跑通和持续帧率。
3. 在 AMD 显卡上试 `--hwdec=d3d11va --d3d11va-zero-copy --vf=amf_frc`。
4. 在 macOS 27 上测 `VTLowLatencyFrameInterpolation` 处理 1080p 的耗时，同时确认 macOS 26 的分辨率上限。

**产出**：在本文末尾追加验证记录。阶段 0 的结论决定后续阶段的顺序。

### 阶段 1：三档开关与防顿挫（两端）

- 设置里新增「播放 → 画面平滑」：关闭（默认）/ 防顿挫 / 运动补偿 2×。在当前机器上不可用的档位置灰，并说明原因。
- 防顿挫：`launch_args` 追加 `--video-sync=display-resample --interpolation --tscale=oversample`。
- Rust 侧新增 `player::vfi` 模块，负责能力探测（`--vf=help`、平台、显卡厂商）、选择后端，以及生成参数和带标签的 `vf`（`@vfi`）。
- 播放中切换走 JSON IPC 的 `vf add/remove @vfi`。如果需要换 hwdec 或渲染后端，就重启 mpv，并恢复播放位置、暂停状态、音轨和字幕。
- **验收**：两端开启防顿挫后，在 60 Hz 屏幕上连续播放 10 分钟无持续掉帧；切换档位不影响续播进度。

### 阶段 2：Windows 硬件插帧

- AMD 走 `amf_frc`，NVIDIA Ampere+ 走 `fruc_vulkan`（以阶段 0 验证通过为前提）。
- 「自动」模式：先短暂实测，达不到实时就自动回退一档。界面上显示当前实际启用的后端和输出帧率。
- **验收**：1080p 23.976 番剧 2× 连续播放 20 分钟，丢帧率低于 0.1%，音画偏差在 ±40 ms 以内。拖进度、换集、切镜头、淡入淡出、片内字幕和 ASS 字幕都没有明显异常。

### 阶段 3：macOS 随包 mpv + MVTools 回退

- macOS 改为随包分发 mpv：确定构建来源（Homebrew 或官方 CI 产物），补齐许可证全文，处理 dylib 签名和公证。同步更新 `THIRD_PARTY_NOTICES.md` 和发版文档。
  - 2026-12-06 已完成：随包 mpv 0.42.0 官方 Apple 芯片构建（`scripts/fetch-mpv-macos.sh`，依赖库都在 mpv.app 内、ad-hoc 签名，要求 macOS 15+）；安装包未签名未公证，与应用本体一致。
- VapourSynth + MVTools 做成可选组件（Windows、macOS 均可），按需下载；`.vpy` 由 AniNest 生成，开启场景检测，并跳过重复帧。
- **验收**：M1/M2 上 1080p 2× 达到阶段 2 的同一标准；没装组件时界面引导下载，下载失败能回退。

### 阶段 4：macOS 系统插帧桥接

- 写一个 VideoToolbox 低延迟插帧的薄滤镜。优先做成 mpv/FFmpeg 滤镜，保持单条播放管线，尽量直接传 `CVPixelBuffer`，避免拷回。可考虑回馈上游。
- macOS 26 上 1080p 切条处理，或降到 720p 再插；macOS 27 直接处理 1080p。
- **验收**：同阶段 2 标准，同时记录功耗。

### 阶段 5：RIFE 增强包（可选）

- Windows：NVIDIA 用 TensorRT，AMD 用 DirectML，Intel 用 ncnn Vulkan 或 OpenVINO；只发单个模型（RIFE 4.25 或 4.25-lite）和所需后端。
- TensorRT 引擎缓存要能感知驱动和分辨率的变化；首次生成引擎时界面上要有进度提示。
- 不放进主安装包，用户自行下载，并明确告知体积和硬件门槛。

## 5. 风险

1. **动画画格节奏。** 番剧常有「一拍二、一拍三」的有意重复帧，硬切镜头多，细线条多。块匹配（MVTools、AMF）和 AI 插帧都容易在这些地方产生拉扯、块状伪影或线条抖动。必须开启场景检测和重复帧跳过，并用真番剧做观感验收。
2. **`fruc_vulkan` 能否在 mpv 里跑通未经验证。** 跑不通时，NVIDIA 用户退到 MVTools 或 RIFE 增强包。
3. **解码与链路开销。** CPU 拷回、RGB/YUV 转换、HDR 元数据、显存带宽和模型预热，往往比模型本身更早成为瓶颈。只跑推理达标，不代表整条播放链路达标。
4. **mpv 的 vapoursynth 滤镜标注「仅限专家」**：seek 时会重载脚本，回退和稳定性需要自己兜底。
5. **硬件碎片化。** `amf_frc` 支持哪些显卡未知；VT 低延迟插帧有分辨率上限，而且随系统版本变化。
6. **许可证。**
   - 可以随包分发：mpv、FFmpeg 的 LGPL/GPL 构建（不得用 `--enable-nonfree`）、MVTools（GPL-2.0+）、vs-mlrt（GPL-3.0）、RIFE 模型（MIT）、AMF SDK（MIT）、MoltenVK（Apache-2.0）。
   - 不能随包：NvOFFRUC。TensorRT 的再分发条款需单独核对。
   - ButterEye（AGPL-3.0）只参考思路，不搬代码；mpv_PlayKit 的许可证未确认，复用前要先核实。
   - 每个随包分发件都要登记版本、来源、哈希和许可证全文。
7. **数据可靠性。** 本文性能数字大多来自单机、单一第三方测试，有的口径也不明确（是输入帧还是输出帧）。

## 6. 参考

- mpv 选项手册 [options.rst](https://github.com/mpv-player/mpv/blob/master/DOCS/man/options.rst)、滤镜手册 [vf.rst](https://github.com/mpv-player/mpv/blob/v0.42.0/DOCS/man/vf.rst)
- Apple：[VTLowLatencyFrameInterpolationConfiguration](https://developer.apple.com/documentation/videotoolbox/vtlowlatencyframeinterpolationconfiguration)、[WWDC25 session 300](https://developer.apple.com/videos/play/wwdc2025/300/)
- [dubhater/vapoursynth-mvtools](https://github.com/dubhater/vapoursynth-mvtools)、[open-svpflow](https://github.com/Z1xus/open-svpflow)（Apache-2.0，SVPflow 的重实现，可与 MVTools 对比）
- RIFE：[Practical-RIFE](https://github.com/hzwer/Practical-RIFE)、[VapourSynth-RIFE-ncnn-Vulkan](https://github.com/styler00dollar/VapourSynth-RIFE-ncnn-Vulkan)、[vs-rife](https://github.com/HolyWu/vs-rife)、[vs-mlrt](https://github.com/AmusementClub/vs-mlrt)（[RIFE 基准 wiki](https://github.com/AmusementClub/vs-mlrt/wiki/RIFE)）、[rife-metal](https://github.com/cinemore/rife-metal)
- 动画画格处理：[VS-DRBA](https://github.com/routineLife1/VS-DRBA)
- 整合参考：[mpv_PlayKit](https://github.com/hooke007/mpv_PlayKit)（分包方式可借鉴）、[ButterEye](https://github.com/MiguelCarino/ButterEye)（实测选择引擎的思路）、[SVP 的 mpv 接法](https://www.svp-team.com/wiki/SVP%3Ampv)
- 调研过程：2026-12-05 由一路 Claude 子智能体和一路 Codex CLI 独立调研，主会话交叉核对后汇总。

## 7. 验证记录

（阶段 0 起在此追加：日期、硬件、系统 / 驱动版本、命令、结果。）

### 2026-12-06 · macOS 插帧实测（阶段 0 第 4 项）

- 硬件与系统：Apple M6，macOS 27.2.1，Xcode SDK 27.2。
- 片源：#48 对比用的两段 30 秒样片，刀剑神域（720p 23.976 fps，日式番剧）和将夜（1080p 25 fps，真人剧，用来测连续运动）。
- 测试工具：临时写的 ObjC 小程序，由 ffmpeg 解码出原始帧经管道输入，调用 `VTFrameProcessor` 同步接口，每对相邻帧插 1 帧（相位 0.5）。RIFE 用 nihui/rife-ncnn-vulkan 20221029 macOS 版（MoltenVK）加 `rife-v4.6` 模型，与 Windows 版相同。

**速度（每生成一个中间帧的耗时；2× 实时上限：24p 约 41.7 ms，25p 40 ms）**

| 方案 | 720p | 1080p | 按实时节奏输入 | 备注 |
|---|---|---|---|---|
| VT 低延迟（`VTLowLatencyFrameInterpolation`） | 2.0 ms | 6.9 ms | 720p 4.4 ms，1080p 12.9 ms | 只支持 `420v`；最大边 1920、最多 2,073,600 像素（macOS 27 接口返回值），1440p 起建会话失败；首次建会话约 1.8 s |
| VT 高质量 Normal（`VTFrameRateConversion`） | 12.2 ms | 10.7 ms | 720p 22.6 ms | 只支持 `RGhA`（半精度 RGBA），需要额外的格式转换 |
| VT 高质量 Quality | 18.0 ms | 16.3 ms | 1080p 21.9 ms（p95 25.4） | 同上 |
| RIFE v4.6 ncnn（MoltenVK） | 约 33 次/秒（约 30 ms） | 约 14 次/秒（约 70 ms） | — | 含 PNG 读写，线程加到 8:8:8 也不再变快，可视为 GPU 上限；1080p 达不到实时 |

**画质**

- 抽帧还原测试：取偶数帧插出中间帧，与真实奇数帧比较亮度 PSNR，单位 dB。表中每格依次为 VT 低延迟 / VT 高质量 Quality / RIFE。
  - 将夜，运动帧 89 对：37.98 / 39.25 / 39.47（两帧直接混合为 31.98）。
  - 刀剑神域，运动帧 56 对：36.49 / 37.84 / 38.08。番剧常按 2 拍、3 拍作画，真实中间帧往往等于某一侧，所以这项分数偏向「混合」和「重复」，只作参考。
- 目视对比（刀剑神域 #138，转头大动作）：VT 低延迟把整张脸糊成一团，VT 高质量出现半透明的双重脸，RIFE 生成了完整、合理的一帧。小幅运动（#151）和真人剧镜头上三者差别不大。

**结论**

1. M6 上 VT 两个接口都能实时，但番剧大动作镜头的画质明显不如 RIFE。VT 低延迟的糊脸问题不能接受，不适合作为番剧的默认方案。
2. RIFE ncnn 经 MoltenVK 在 M6 上处理 720p 能实时，余量约 35%，与 Windows 默认的处理高度 720 一致；1080p 达不到实时。M1/M2 这类较弱的芯片预计连 720p 也不够（第三方数据：M2 处理 1080p 约 9 fps）。
3. 建议 Mac 端的路线：
   - 复用 Windows 的 VapourSynth 管线，首选 RIFE（处理高度 720），按芯片实测决定是否开放。
   - VT 高质量接口作为不用下载组件的备选，需要写 VapourSynth 插件，并解决半精度 RGBA 的格式转换。
   - 前提仍是 macOS 随包分发 mpv（阶段 3）。
4. 未覆盖：功耗与温度、长时间播放、M1–M5 的基础款芯片、在 mpv 里与渲染同时占用 GPU 时的实际余量，以及 CoreML / ANE 版 RIFE。

**RIFE 瓶颈分析（同日补测）**

- 瓶颈在 GPU 计算：运行时 GPU 占用 95–100%（ioreg `Device Utilization %`，空闲时 15%）；把 PNG 换成 JPG、读写线程加到 8 个，吞吐都不变。
- 耗时与像素数成正比，约 35 ms/百万像素：360p 9.3 ms，540p 20.2 ms，720p 29.7 ms，1080p 75.6 ms。降低处理高度是最直接的手段，540p 余量约 50%。
- 按 `flownet.param` 估算每帧算量：720p 约 79 GFLOP，1080p 约 175 GFLOP，大部分卷积在 1/4 到 1/8 分辨率上。实际算力约 2.3–2.7 TFLOPS，约为 12 核 GPU 着色器峰值（估算约 5 TFLOPS）的一半，对 ncnn 来说属于正常水平。
- ncnn 经 MoltenVK 只能用通用计算着色器，用不到 M5 起 GPU 内置的神经加速器（Metal 4 张量接口），也用不到 ANE。要明显提速只能换后端（Metal 原生或 CoreML），收益未验证。
- 运行时 CPU 约占 5 核，不影响吞吐；实际播放不走 PNG，CPU 和功耗需要在 VapourSynth 插件里另测。

**换后端实测：CoreML / PyTorch MPS / rife-metal（同日）**

- 模型与 ncnn 相同：RIFE v4.6（vs-rife Release 的 `flownet_v4.6.pkl`，网络定义取自 vs-rife 的 `IFNet_HDv3_v4_6.py`）。coremltools 9.0 + torch 2.15 转换，fp16，固定输入尺寸，timestep 和 warp 网格作为常量烘进模型。CoreML 耗时用 Python `predict` 测，含输入输出拷贝。
- 每生成一个中间帧的耗时（ms）：

| 后端 | 540p | 720p | 1080p |
|---|---|---|---|
| ncnn（MoltenVK） | 20.2 | 29.7 | 75.6 |
| CoreML fp16 · GPU（`CPU_AND_GPU`） | **8.7** | **18.8** | **33.4** |
| CoreML fp16 · ANE（`CPU_AND_NE`） | 14.2 | 400 | 861 |
| CoreML fp16 · `ALL` | 14.2 | 74 | 190 |
| PyTorch MPS fp16 / fp32 | 18.0 / 25.4 | 35.2 / 51.0 | 68.3 / 94.9 |
| rife-metal 0.1.8（MPSGraph，自带 v4.25） | hq 约 250–310，balanced 79 | hq 约 435–800，balanced 113 | balanced 404 |

- 精度：在 7 对真实帧上与 PyTorch fp32 参考比较，CoreML fp16 平均 53–60 dB，ncnn 平均 60–61 dB，肉眼都看不出差别。
- 结论：
  1. CoreML 走 GPU 比 ncnn 快 1.6–2.3 倍，1080p 每帧 33 ms，24p 片源 2× 也能实时；720p 余量约 55%。按估算的算量，1080p 约合 5 TFLOPS，已达到着色器峰值估算值，推测用上了 GPU 神经加速器（未证实）。
  2. ANE 只在 540p 能整图运行（14 ms，基本不占 GPU，省电方面有吸引力）；720p 起大部分算子退回 CPU，反而变慢。较大分辨率要跑在 ANE 上，需要切块或换算子，没有尝试。
  3. PyTorch MPS 比 ncnn 还慢；rife-metal 0.1.8 慢一个数量级，波动也大，都不考虑。
  4. Mac 端 RIFE 改用 CoreML：转好的 `.mlpackage`（fp16，13–22 MB，其中烘进去的常量随分辨率变大）可以按处理高度各备一份，或改用可变尺寸输入。下一步要验证：在 VapourSynth 插件里调用 CoreML（`MLModel` + `IOSurface` 输入，避免拷贝），与 mpv 渲染同时占用 GPU 时的余量，以及 M1–M4 上的速度。

**稳定性复测（同日，三角洲录制 1080p60 游戏画面，95–115 s 高动态段）**

- 三轮重复测试，每轮各方案的数字与片源无关、轮间差异小：
  - VT 低延迟 1080p：6.83–6.89 ms。
  - VT 高质量 Q 1080p：17.2–20.4 ms。
  - CoreML GPU：720p 13.9–14.2 ms，1080p 31.5–32.1 ms（p99 33.6–37.0）。
  - CoreML ANE 540p：14.3–14.4 ms。
- CoreML 在随机噪声、游戏、真人剧、静止画面上的耗时都在 31 ms 左右，算量与内容无关。第一次复测曾测到 59 ms，原因是测试脚本传入的数组不连续，CoreML 在计时区间内多做了一次重排拷贝。实际插件要在 GPU 上直接准备好 CHW / fp16 输入。
- CoreML GPU 1080p 连续跑 180 s（4534 次），每 20 s 的平均值在 31.8–33.1 ms 之间，没有降频。
- ncnn 720p 在游戏帧上要 41–51 ms，比番剧帧上的 30 ms 慢，推测是细节多的 PNG 读写拖慢了（未证实）；连续跑时也在 45–48 ms。
- 长时间测试也没有降频：VT 高质量 Q 1080p 连续 3 遍 × 1200 帧，每遍平均 15.5–16.2 ms；VT 低延迟 1080p 连续 3 遍 × 3000 帧，每遍 6.59–6.66 ms；ncnn 720p 连续 5 遍，从 47.9 ms 降到 39.1 ms（越跑越快，可能是文件缓存的作用）。
- 60→30 抽帧还原（同一段，前 240 帧，排除重复帧后 119 对；RGB PSNR）：
  - 全部：VT 低延迟 23.59 / VT 高质量 23.30 / RIFE ncnn 23.60 / RIFE CoreML 23.62 dB；两帧混合 20.96，重复前帧 19.09。
  - 运动量前 25%：19.73 / 19.57 / 19.69 / 19.70 dB；两帧混合 17.08。
  - 四种方案的分数几乎相同，PSNR 区分不出差异。游戏在 30 fps 下帧间位移很大，录制的帧间隔也不完全均匀，真实中间帧不一定正好落在 0.5 处。
- 目视对比（运动最大的 3 对，裁出变化最大的区域）：
  - 快速甩镜头时四种方案都会出错。VT 低延迟最差，大片画面被撕碎或糊成色块。VT 高质量多为半透明重影。RIFE 的结构最完整，但大位移处有拉扯变形。
  - 画面上固定不动的叠加层（游戏 HUD 文字）会被运动背景带着走：VT 高质量最明显，文字整行出现两份；RIFE 也有轻微重复。这和番剧里的字幕、台标是同一个问题，Windows 版的 C+「静止像素保留」正是针对它。Mac 版要沿用。
- 结论不变：RIFE（CoreML）质量最好或与 VT 高质量持平，速度可实时；VT 低延迟在大动态画面上不可用。

### 2026-12-06 · Mac 端落地：VapourSynth + CoreML RIFE

- 方案：与 Windows 共用 `interp.vpy` 和设置项，插帧组件按平台分发。Mac 组件 `vfi-runtime-mac-r1`（macOS 15+ · Apple Silicon，下载约 76 MB，解压约 174 MB）包含：
  - 官方 mpv v0.42.0 macOS 构建（自带 vapoursynth 滤镜）。开插帧时改用组件内的 mpv。
  - VapourSynth R82 wheel，加上 python-build-standalone CPython 3.12。VSScript 通过 `$XDG_CONFIG_HOME/vapoursynth/vapoursynth.toml` 找 Python，由 `enhance.rs` 按实际路径写入。
  - 自写的插件 `librifeml.dylib`（`scripts/vfi-macos/rifeml.m`）：RGBS 输入、2× 输出，补边到最近的枚举尺寸，用 vImage 做 fp16 转换。
  - RIFE v4.6 的 CoreML 模型（`rife-v4.6.mlmodelc`）：枚举尺寸，H ∈ {384, 544, 736, 1088} × W ∈ {512 … 1920}。可变尺寸（RangeDim）比固定尺寸慢约 45%，枚举尺寸与固定尺寸一样快。
- 构建：`scripts/build-vfi-runtime-macos.sh`。下载件全部固定 SHA-256；模型转换在临时 uv 环境里完成，并带精度自检。
- 和 Windows 的差异：
  - 没有 `misc.SCDetect`，场景切换改用 `PlaneStats` 帧差。
  - 处理尺寸上限 1920×1080。
- 修正（两端共用）：容器 fps 未知时（部分 mkv 不写 DefaultDuration），输出帧时长改按源帧的实际时长减半。这修复了 25 fps 片源被当成 23.976 导致的音画漂移和掉帧。单帧时长小于 1/35 s 的帧直接透传，不送进 RIFE。
- 实测（M6，组件 zip 实装后用 mpv 播放）：
  - 插件内单帧耗时：540p 7 ms，720p 12.4 ms，1080p 27.2 ms。
  - SAO 720p24 输出 47.952 fps，0 掉帧，开不开 C+ 都一样。
  - 将夜 1080p25 输出 50 fps，0 掉帧。
  - 1080p 源分辨率加 C+，24 s 内掉 1 帧。
  - 60 fps 片源直接透传。
- 未做：
  - M1–M4 上的速度。
  - ANE 切块。
  - 输入零拷贝（`IOSurface`）。
