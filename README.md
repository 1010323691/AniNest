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
  <a href="docs/guide/deploy.md"><img src="https://img.shields.io/badge/Docker-amd64-a9cdf2?style=flat-square" height="18" alt="Docker amd64"></a>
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

**AniNest 番栖** 是开源追番工具，支持 Windows、macOS、Android 和 NAS / Docker。

## 选择追番方式

**[在线追番](docs/guide/online.md)** 适合想马上看一集的时候。选集后比较字幕、清晰度和实测速度，选好来源就能边下边播。可提前缓冲下一集，换源时保留观看进度。

**[资源库模式](docs/guide/subscription.md)** 适合收藏整季。设置目录和选版偏好后，订阅的番剧会自动下载新集、补齐缺集，按系列和季归档，剧场版单独整理。

Android 独立版仅支持在线追番，进度保存在手机。桌面客户端和浏览器连接同一台 NAS 时可共享进度。

<details>
<summary>对比两种模式的功能、存储和平台支持</summary>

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

</details>

## 功能亮点

- **发现与订阅**　按季度浏览新番、查放送时间表或搜索番名。在「我的番剧」限定下载集数，查看缺集提示。
- **自动选版**　按字幕组、字幕和清晰度筛选，设置降级顺序、自动洗版和停滞换源。
- **下载与整理**　内置 libtorrent，可限制速度和做种量。同一文件系统可用[硬链接](docs/guide/library.md)节省空间。
- **播放与续看**　从上次的进度继续播放。字幕、音轨、跳过片头片尾和桌面画质增强的支持情况取决于[平台与片源](docs/guide/online.md#平台限制)。

## 快速开始

> [v1.2.1](https://github.com/1010323691/AniNest/releases/tag/v1.2.1) 起各端都能登录 AniNest 账号，包括 NAS / Docker 网页：登录后追番和观看进度跨设备、跨服务器同步，并能看到更多弹幕；同步来的番由你选择是否下载，不会自动开始。不登录也能使用原有功能。

- **[Windows](docs/guide/windows.md)**　Windows 10 / 11 x64，下载 `-setup.exe`，本机运行或连接 NAS
- **[macOS](docs/guide/getting-started.md#安装)**　Apple 芯片，下载 `.dmg`，本机运行或连接 NAS
- **[Android](docs/guide/android.md)**　ARM64、Android 8.0+，独立在线追番
- **[NAS / Docker](docs/guide/deploy.md)**　用 [Docker 镜像](https://github.com/1010323691/AniNest/pkgs/container/aninest)部署，集中下载和管理，手机和电脑可共享服务端数据

从 [Releases](https://github.com/1010323691/AniNest/releases/latest) 下载桌面版，按[首次引导](docs/guide/getting-started.md#首次启动引导)选择本地运行或连接 NAS。远程播放时，请同步更新桌面客户端和 Docker 服务端。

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
- 放送时刻、完结时间、译名等补充数据来自 [bangumi-data](https://github.com/bangumi-data/bangumi-data)（CC BY 4.0），经筛选并与 Bangumi 资料核对后使用；片头片尾时间来自 [AniSkip](https://api.aniskip.com)；弹幕来自[弹弹play开放弹幕网络](https://www.dandanplay.com/)；手机发现页头图的横幅图来自 [AniList](https://anilist.co/)。
- 本软件按「原样」提供，不附带任何明示或暗示的担保，详见 GPL-3.0 第 15、16 条。

</details>

**隐私与流量** · 接入 AniNest 云服务的版本：登录账号后，播放时向云服务查询这一集的弹幕，不登录不查询；界面在前台时每 2 分钟报到一次，只含匿名设备编号、平台和版本号，用于统计在线人数；登录后云服务会保存你的邮箱、昵称和发出的弹幕（其他观众可见），记录你每天读取弹幕的次数（只计数，不记是哪部番），并同步你的追番、追番设置和每集观看进度（只有你自己能取回，可在账号页关闭；自定义 RSS 地址和资源站不上传）。除此之外不含遥测，设置环境变量 `ANINEST_CLOUD_URL` 为空可完全关闭云服务。BT 测速、预缓冲和播放会缓存数据，也可能向其他节点上传已校验分片。自部署配置了弹幕凭据时，播放追番的剧集会向 api.dandanplay.net 查询弹幕，请求只包含 Bangumi 条目号和弹弹play剧集号。手机发现页会按 MAL 条目号向 graphql.anilist.co 查询头图横幅。使用计费网络前请查看[网络说明](docs/guide/sources.md#测速与流量)。

## 鸣谢

- **[libtorrent-rasterbar](https://github.com/arvidn/libtorrent)**　BT 下载内核
- **[mpv](https://mpv.io/)**　桌面版播放器（含 [FFmpeg](https://ffmpeg.org/)、[libass](https://github.com/libass/libass)）
- **[AndroidX Media3](https://github.com/androidx/media)**　Android 播放器，使用 FFmpeg 扩展补充音频解码
- **[Tauri](https://tauri.app/)**　桌面与 Android 应用框架
- **[Bangumi 番组计划](https://bgm.tv/)**　番剧资料 API
- **[bangumi-data](https://github.com/bangumi-data/bangumi-data)**　放送时刻、完结时间、译名等补充数据（CC BY 4.0）
- **[AniSkip](https://api.aniskip.com)**　片头片尾时间
- **[弹弹play开放弹幕网络](https://www.dandanplay.com/)**　弹幕
- **[AniList](https://anilist.co/)**　发现页头图横幅

以及 Tokio、axum、SQLx、React、Vite 等众多开源库。第三方组件的许可证全文随安装包与 Docker 镜像分发，说明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 许可证

AniNest 以 [GNU 通用公共许可证第 3 版（GPL-3.0-only）](LICENSE) 发布：可以自由使用、修改和再分发；分发修改版本时须同样以 GPL-3.0 开源并保留版权与许可声明。随应用分发的第三方组件各自遵循其许可证。

<p align="center"><img src="docs/images/mascot-wave.webp" alt="吉祥物番栖" width="240"></p>

<p align="center"><sub>Made with ❤ for anime fans · 吉祥物「番栖」与 README 配图为本项目专门制作</sub></p>
