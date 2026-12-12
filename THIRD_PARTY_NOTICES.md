# 第三方组件声明

本文件说明主要组件的用途与分发方式。全部第三方组件及许可证全文由 `npm run licenses`（scripts/third-party-licenses.mjs）在打包时生成为 `THIRD_PARTY_LICENSES.txt`，不入库；安装包（`LICENSE.txt`、`THIRD_PARTY_LICENSES.txt`）与 Docker 镜像（`/usr/share/doc/aninest/`）都会附带。

## 随应用分发的运行组件

| 组件 | 用途 | 许可证 | 源码 | 状态 |
| --- | --- | --- | --- | --- |
| AndroidX Media3 1.9.2 | Android 播放器和 FFmpeg JNI 扩展 | Apache-2.0 | https://github.com/androidx/media/tree/1.9.2 | Android |
| FFmpeg 8.1.4 | Android 音频解码，静态链接至 libffmpegJNI.so | LGPL-2.1-or-later | https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz | 构建及重新链接见 scripts/android-audio.sh |
| Android NDK libc++ | Android C++ 运行时 | Apache-2.0 WITH LLVM-exception | https://github.com/llvm/llvm-project/tree/main/libcxx | Android |
| libtorrent-rasterbar 2.0.16 | 内嵌下载内核（与 qBittorrent 同一内核），静态链接 | BSD-3-Clause | https://github.com/arvidn/libtorrent | 已接入（ADR 0003） |
| try_signal | libtorrent 依赖（磁盘映射错误处理），静态链接 | BSD-3-Clause | https://github.com/arvidn/try_signal | 已接入 |
| Boost 1.89（仅头文件） | libtorrent 依赖 | BSL-1.0 | https://www.boost.org/ | 已接入 |
| mpv | 播放器 | GPL-2.0+ 或 LGPL-2.1+（取决于构建选项） | https://github.com/mpv-player/mpv | Windows 构建时由 scripts/fetch-mpv.ps1 下载固定版本并校验 SHA-256，同时放入 mpv 与 libass 的许可证全文（`mpv/licenses/`）；macOS（Apple 芯片）由 scripts/fetch-mpv-macos.sh 下载 mpv 0.42.0 官方构建（mpv.app，要求 macOS 15+）并校验 SHA-256，许可证全文在 `mpv/licenses/`；开启插帧时改用插帧组件里的同一官方构建（见下文插帧组件） |
| FFmpeg | mpv 解码 | LGPL-2.1+ / GPL（取决于构建选项） | https://github.com/FFmpeg/FFmpeg | 随 mpv 构建 |
| FFmpeg 8.1.4（精简构建） | Docker 镜像：Safari 解不了的音轨（DTS、TrueHD、MP3 等）转成 AAC | LGPL-2.1+ | https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz | 由 Dockerfile 从官方源码包（校验 SHA-256）构建，只含 MKV 解封装、音频解码和 AAC 编码；作为独立程序调用，许可证全文在镜像的 `/usr/share/doc/aninest/` |
| libass | ASS 字幕渲染 | ISC | https://github.com/libass/libass | 随 mpv 构建 |
| Vulkan 加载器（vulkan-1.dll） | mpv 的 Windows 构建硬依赖；没有显卡 Vulkan 驱动的电脑上也能让 mpv 启动 | Apache-2.0 / MIT | https://github.com/KhronosGroup/Vulkan-Loader | Windows 构建时由 scripts/fetch-mpv.ps1 从 LunarG 运行时组件包取固定版本并校验 SHA-256，许可证全文在 `mpv/licenses/vulkan-runtime-LICENSE.txt` |
| AMD FSR 1 着色器（AMD_FSR_rgb_RT.glsl） | 设置里的「超分」：画面需要放大时用 FSR 放大并锐化 | MIT | 取自 https://github.com/Kristijan1001/MPVonCrack（HyperMPV）提交 c6d17bee 的 `portable_config/shaders/`，是 AMD FidelityFX FSR 1 的 mpv 改版 | 编进桌面版程序（`src-tauri/src/player/shaders/`），版权声明保留在文件头 |
| 插帧组件（Windows）：Python 3.14 embeddable、VapourSynth R82、MiscFilters R2、VapourSynth-RIFE-ncnn-Vulkan（含 ncnn）、RIFE v4.6 模型 | 设置里的「2× 插帧」 | PSF-2.0、LGPL-2.1、LGPL-2.1、MIT（ncnn 为 BSD-3-Clause）、MIT | 见组件内 `SOURCES.txt` | 不进安装包：由 `scripts/build-vfi-runtime.ps1` 从各上游官方发布按固定 SHA-256 打包成 zip，发布在本项目 GitHub Releases（标签 `vfi-runtime-<版本>`），用户开启插帧时下载并校验；许可证全文在组件的 `licenses/` |
| 插帧组件（macOS，Apple 芯片）：mpv 0.42.0 官方 macOS 构建（含 FFmpeg、libass 等）、CPython 3.12（python-build-standalone）、VapourSynth R82、RIFE v4.6 模型（转为 CoreML）、rifeml 插件（本项目） | 设置里的「2× 插帧」 | GPL-2.0+、PSF-2.0、LGPL-2.1、MIT、本项目许可证 | 见组件内 `SOURCES.txt` | 不进安装包：由 `scripts/build-vfi-runtime-macos.sh` 从各上游官方发布按固定 SHA-256 打包成 zip，发布在本项目 GitHub Releases（标签 `vfi-runtime-mac-<版本>`），用户开启插帧时下载并校验；许可证全文在组件的 `licenses/` |

## 主要开发依赖

fast2s（MIT，繁体转简体）、hls.js（Apache-2.0，Chromium 上播放转码后的 HLS）、Tauri（MIT/Apache-2.0）、React（MIT）、Vite（MIT）、axum（MIT）、SQLite（公有领域）、Tailwind CSS（MIT）、Radix UI（MIT）、Lucide（ISC）、TanStack Query（MIT）、Zustand（MIT）、i18next（MIT）、SQLx（MIT/Apache-2.0）、cxx（MIT/Apache-2.0）、Tokio（MIT）、Reqwest（MIT/Apache-2.0）、quick-xml（MIT）、Tracing（MIT）、keyring（MIT/Apache-2.0）。

## 外部服务

- Bangumi 番组计划 API（https://bangumi.github.io/api/）：番剧元数据，遵循其 API 使用规范。
- bangumi-data（https://github.com/bangumi-data/bangumi-data）：放送时刻、完结时间、简繁英译名、资源站搜索词等补充数据，CC BY 4.0（https://creativecommons.org/licenses/by/4.0/），版权归 bangumi-data 贡献者。运行时按月从 jsDelivr 或 GitHub 获取单月数据文件，经筛选、与 Bangumi 资料核对后使用，不随应用分发；资源站只取数据里的番剧 ID 与搜索词，不使用其中的站点地址。
- 资源站：AniNest 不内置任何资源站地址，由用户自行添加公开的 RSS 订阅源。AniNest 不托管、不分发任何内容。
