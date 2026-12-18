<div align="center">

<img src="docs/images/banner.webp" alt="AniNest 番栖：一键追番，自在观看" width="100%">

<p>
  <a href="https://github.com/1010323691/AniNest/releases/latest"><img src="https://img.shields.io/github/v/release/1010323691/AniNest?style=flat-square&amp;color=e8578a&amp;label=&amp;logo=github" height="18" alt="最新版本"></a>
  <a href="https://github.com/1010323691/AniNest/releases"><img src="https://img.shields.io/github/downloads/1010323691/AniNest/total?style=flat-square&amp;color=e8578a&amp;label=downloads" height="18" alt="发布附件总下载量"></a>
  <a href="https://github.com/1010323691/AniNest/pkgs/container/aninest"><img src="https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fghcr-badge.elias.eu.org%2Fapi%2F1010323691%2FAniNest%2Faninest&amp;query=%24.downloadCountRaw&amp;label=pulls&amp;logo=docker&amp;logoColor=white&amp;style=flat-square&amp;color=e8578a" height="18" alt="Docker 镜像拉取量（GHCR）"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/GPL--3.0-e8578a?style=flat-square" height="18" alt="GPL-3.0"></a>
  <br>
  <a href="docs/guide/windows.md"><img src="https://img.shields.io/badge/Windows-x64-a9cdf2?style=flat-square" height="18" alt="Windows x64"></a>
  <a href="docs/guide/getting-started.md#安装"><img src="https://img.shields.io/badge/macOS-arm64-a9cdf2?style=flat-square" height="18" alt="macOS arm64"></a>
  <a href="docs/guide/android.md"><img src="https://img.shields.io/badge/Android-arm64-a9cdf2?style=flat-square" height="18" alt="Android arm64"></a>
</p>

<p>
  <b>简体中文</b> · <a href="README.en.md">English</a>
</p>

<p>
  <a href="https://github.com/1010323691/AniNest/releases/latest">下载</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="docs/guide/online.md">在线追番</a> ·
  <a href="docs/guide/deploy.md">部署指南</a> ·
  <a href="docs/guide/faq.md">常见问题</a>
</p>

</div>

**AniNest 番栖，一站式开源追番工具。**

在放送时间表里发现新番，追番后可以逐集选源、边下边播，也可以让 AniNest 自动下载、整理入库。支持 Windows、macOS、Android 和 NAS / Docker 部署。

> [v1.0.6](https://github.com/1010323691/AniNest/releases/tag/v1.0.6) 修复了移动端全屏画面偏移，以及从 iPhone 主屏幕打开后播放页状态栏残留灰色遮罩的问题。
>
> 从 [Releases](https://github.com/1010323691/AniNest/releases/latest) 下载桌面版或 Android 安装包。远程播放时，请同步更新桌面客户端和 Docker 服务端。

## 选择追番方式

| 能力 | 在线追番模式 | 资源库模式 |
| --- | --- | --- |
| 发现与订阅 | ✓ | ✓ |
| 逐集选源、边下边播 | ✓ | — |
| 自动下载与补集 | — | ✓ |
| 自动整理入库 | — | ✓ |
| 播放已有入库文件 | 有资源库时优先播放 | ✓ |
| 为媒体服务器整理新文件 | — | ✓ |
| 存储 | 临时缓存 | 下载目录与媒体库 |
| Android 独立版 | ✓ | — |

**在线追番**适合想直接看一集的用户。选好已播出的剧集后，查看可用版本和测速结果，点选即可缓冲。

**资源库模式**适合持续收藏。配好目录和偏好后，AniNest 按以下流程处理新集。

<p align="center"><img src="docs/images/workflow.webp" alt="发现番剧 → 一键追番 → 自动下载 → 整理入库 → 原生播放" width="100%"></p>

## 功能亮点

<img src="docs/images/feature-discover.webp" alt="" width="36" align="left">

**发现番剧**<br>
按季度浏览新番、查放送时间表，搜索番名查看详情。

<img src="docs/images/feature-follow.webp" alt="" width="36" align="left">

**追番订阅**<br>
在「我的番剧」管理订阅，给长篇限定下载范围，查看缺集提示。

**在线播放** · [选源指南](docs/guide/online.md)<br>
逐集选源，连续测速，预缓冲下一集，换源时保留观看进度。

<img src="docs/images/feature-pick.webp" alt="" width="36" align="left">

**智能选种**<br>
按字幕组、字幕和清晰度筛选，设置降级顺序、自动洗版和停滞换源。

<img src="docs/images/feature-engine.webp" alt="" width="36" align="left">

**自动下载**<br>
内置 libtorrent，管理任务、限制速度和做种量，无需另装下载器。

<img src="docs/images/feature-library.webp" alt="" width="36" align="left">

**整理入库**<br>
按系列和季度归档，单独整理剧场版，同一文件系统可用硬链接节省空间。

<img src="docs/images/feature-play.webp" alt="" width="36" align="left">

**播放体验**<br>
统一播放页支持续播。字幕、音轨、跳过片头片尾和桌面画质增强的可用性取决于平台与片源。

<img src="docs/images/feature-dualmode.webp" alt="" width="36" align="left">

**多平台使用**<br>
桌面可独立运行或连接 NAS，浏览器共享服务端数据，Android 独立版在手机保存记录。

## 快速开始

| 平台 | 安装与使用 |
| --- | --- |
| [Windows](docs/guide/windows.md) | Windows 10 / 11 x64，下载 `-setup.exe`，本机运行或连接 NAS |
| [macOS](docs/guide/getting-started.md#安装) | Apple 芯片，下载 `.dmg`，本机运行或连接 NAS |
| [Android](docs/guide/android.md) | ARM64、Android 8.0+，独立在线追番 |
| [NAS / Docker](docs/guide/deploy.md) | 集中下载和管理，手机、电脑通过浏览器或桌面客户端共享服务端数据 |

从 [Releases](https://github.com/1010323691/AniNest/releases/latest) 下载桌面版，按[首次引导](docs/guide/getting-started.md#首次启动引导)选择本地运行或连接 NAS。手机浏览器可共享 NAS 进度，Android 独立版保留自己的记录。

首次使用请[添加资源站并检测网络](docs/guide/sources.md)。在线追番从详情页选集、选源。资源库模式先确认目录，点「追番」，等入库后从「我的番剧」播放。

## [文档](docs/README.md)

[播放兼容性](docs/guide/online.md#平台限制) · [订阅与下载](docs/guide/subscription.md) · [整理入库](docs/guide/library.md) · [数据备份](docs/guide/data.md) · [常见问题](docs/guide/faq.md) · [开发指南](docs/dev/development.md)

## 免责声明

AniNest 只是在本地运行的工具软件，**不提供、不托管、不分发任何影视内容**，也不内置任何资源站地址。

<details>
<summary>展开完整声明</summary>

- AniNest 只是一个在本地运行的工具软件，**不提供、不托管、不分发任何影视内容**，也不内置任何资源站地址。所有资源都来自用户自行添加的第三方站点，AniNest 与这些站点没有任何关联。
- 用户需自行确认所添加资源站及所下载内容的合法性，遵守所在国家或地区的法律法规，尊重版权方的权益。请支持正版。
- 因使用本软件产生的任何后果（包括但不限于版权纠纷、数据丢失、设备或网络问题）由使用者自行承担，开发者不承担任何责任。
- 番剧资料来自 Bangumi 番组计划的公开接口，版权归原作者与相关权利方所有。
- 放送时刻、完结时间、译名等补充数据来自 [bangumi-data](https://github.com/bangumi-data/bangumi-data)（CC BY 4.0），经筛选并与 Bangumi 资料核对后使用；片头片尾时间来自 [AniSkip](https://api.aniskip.com)。
- 本软件按「原样」提供，不附带任何明示或暗示的担保，详见 GPL-3.0 第 15、16 条。

</details>

**隐私与流量** · AniNest 不含遥测。BT 测速、预缓冲和播放会缓存数据，也可能向其他节点上传已校验分片。使用计费网络前请查看[网络说明](docs/guide/sources.md#测速与流量)。

## 鸣谢

| 项目 | 用途 |
| --- | --- |
| [libtorrent-rasterbar](https://github.com/arvidn/libtorrent) | BT 下载内核 |
| [mpv](https://mpv.io/) | 桌面版播放器（含 [FFmpeg](https://ffmpeg.org/)、[libass](https://github.com/libass/libass)） |
| [AndroidX Media3](https://github.com/androidx/media) | Android 播放器，使用 FFmpeg 扩展补充音频解码 |
| [Tauri](https://tauri.app/) | 桌面与 Android 应用框架 |
| [Bangumi 番组计划](https://bgm.tv/) | 番剧资料 API |
| [bangumi-data](https://github.com/bangumi-data/bangumi-data) | 放送时刻、完结时间、译名等补充数据（CC BY 4.0） |
| [AniSkip](https://api.aniskip.com) | 片头片尾时间 |

以及 Tokio、axum、SQLx、React、Vite 等众多开源库。第三方组件的许可证全文随安装包与 Docker 镜像分发，说明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 许可证

AniNest 以 [GNU 通用公共许可证第 3 版（GPL-3.0-only）](LICENSE) 发布：可以自由使用、修改和再分发；分发修改版本时须同样以 GPL-3.0 开源并保留版权与许可声明。随应用分发的第三方组件各自遵循其许可证。

<p align="center"><img src="docs/images/mascot-wave.webp" alt="吉祥物番栖" width="240"></p>

<p align="center"><sub>Made with ❤ for anime fans · 吉祥物「番栖」与 README 配图为本项目专门制作</sub></p>
