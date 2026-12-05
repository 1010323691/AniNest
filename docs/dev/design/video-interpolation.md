# 播放插帧（VFI）开发目标

> 状态：调研完成，未开工（2026-12-05）。本文是开发目标文档：定下方案、分阶段目标和验收标准。性能数字均引自第三方公开测试，正式上线前必须在目标硬件上复测。

## 1. 结论

- **不押单一引擎，按显卡和系统分流。** 界面只给三档：「关闭 / 防顿挫 / 运动补偿 2×」，另有一个默认折叠在高级设置里的「引擎：自动 / 指定」。
- **首版优先用 mpv 已内置、不增加安装包体积的硬件插帧滤镜**：AMD 用 `amf_frc`，NVIDIA 用 FFmpeg 的 `fruc_vulkan`，macOS 用系统自带的 VideoToolbox 低延迟插帧。
- **没有硬件插帧的机器**回退到 VapourSynth + MVTools（CPU 运动补偿），再不行就只开防顿挫或保持原始帧率。
- **AI 插帧（RIFE）只做可选增强包、按需下载，不进主安装包。** Apple Silicon 上不做实时 RIFE。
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
| macOS 26+ · Apple Silicon | 系统 `VTLowLatencyFrameInterpolationConfiguration`，需自写薄桥接滤镜 | VS + MVTools；原生 `rife-metal`（Apache-2.0）待评估 | 实时 RIFE ncnn / CoreML（M2 上 1080p 只有约 8–10 fps） |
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
