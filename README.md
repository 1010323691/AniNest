<div align="center">

<img src="docs/images/banner.webp" alt="AniNest 番栖：一键追番，自在观看" width="100%">

<p>
  <a href="https://github.com/1010323691/AniNest/releases/latest"><img src="https://img.shields.io/github/v/release/1010323691/AniNest?style=flat-square&color=e8578a&label=release" alt="最新版本"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-e8578a?style=flat-square" alt="GPL-3.0"></a>
  <img src="https://img.shields.io/badge/Rust-Tauri%202-a9cdf2?style=flat-square&logo=tauri&logoColor=white" alt="Rust · Tauri 2">
  <img src="https://img.shields.io/badge/React-TypeScript-a9cdf2?style=flat-square&logo=react&logoColor=white" alt="React · TypeScript">
  <img src="https://img.shields.io/badge/BT-libtorrent-f6d49a?style=flat-square" alt="libtorrent">
  <img src="https://img.shields.io/badge/Docker-ready-a9cdf2?style=flat-square&logo=docker&logoColor=white" alt="Docker">
</p>

<p>
  <b>简体中文</b> · <a href="README.en.md">English</a>
</p>

<p>
  <a href="#快速开始">快速开始</a> ·
  <a href="#功能亮点">功能</a> ·
  <a href="docs/README.md">文档</a> ·
  <a href="docs/guide/faq.md">常见问题</a> ·
  <a href="#免责声明">免责声明</a>
</p>

</div>

**AniNest 番栖**是一款开源、本地优先的追番工具。从发现番剧、一键追番、自动下载、整理入库到播放，全部在一个应用里完成。Windows / macOS 桌面版支持**本地一体模式**与**远程客户端模式**（直连 NAS / Docker 服务端，多端共享数据，配置与存储严格隔离），服务端版部署到 NAS 或任意 Docker 主机，也可用浏览器直接访问。

<p align="center"><img src="docs/images/workflow.webp" alt="发现番剧 → 一键追番 → 自动下载 → 整理入库 → 原生播放" width="100%"></p>

> [!IMPORTANT]
> 装好后**必须先完成配置**（首次启动的引导会带你做）：
> - **资源站（必需）**：AniNest 不内置任何资源站，也不托管、不分发任何内容。在「设置 → 资源站」粘贴你自己的资源站链接，见 [资源站](docs/guide/sources.md)。
> - **备用数据源或代理（中国大陆必需）**：番剧资料来自 Bangumi 番组计划，中国大陆无法直连。在「设置 → 高级设置 → 网络」选一个备用数据源或填写代理，见 [网络与备用数据源](docs/guide/network.md)。

## 功能亮点

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/feature-discover.webp" alt="" width="64" align="left">
      <b>发现番剧</b><br>
      <sub>每周放送时间表、当季与历史季度新番、搜索，资料来自 Bangumi 与 bangumi-data</sub>
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/feature-follow.webp" alt="" width="64" align="left">
      <b>一键追番</b><br>
      <sub>多个资源站同时搜索、去重，核对番名与集数，续作、剧场版、同名番不会误下</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/feature-pick.webp" alt="" width="64" align="left">
      <b>聪明选版本</b><br>
      <sub>按字幕、清晰度自动挑选或指定字幕组，支持降级顺序、自动洗版、停滞换源</sub>
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/feature-engine.webp" alt="" width="64" align="left">
      <b>内嵌下载内核</b><br>
      <sub>内置 libtorrent，不用另装下载软件；限速、做种上限、只下需要的文件</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/feature-library.webp" alt="" width="64" align="left">
      <b>整理入库</b><br>
      <sub>续作分季、衍生作品进 Specials，硬链接不占双份空间，Jellyfin / Emby / Plex 直接识别</sub>
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/feature-play.webp" alt="" width="64" align="left">
      <b>应用内播放与画质增强</b><br>
      <sub>三端统一播放页，纯 Rust 解析 MKV 字幕/字体、macOS/Safari 实时转封装 HLS；桌面本地模式支持 FSR 超分与 2× RIFE 插帧及随包 mpv 自动接管</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/feature-notify.webp" alt="" width="64" align="left">
      <b>新番通知</b><br>
      <sub>新集入库、缺集、下载失败等事件推送到系统通知、Telegram 或 Bark</sub>
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/feature-dualmode.webp" alt="" width="64" align="left">
      <b>双运行模式与多端协同</b><br>
      <sub>桌面端支持本地一体与远程客户端模式直连 NAS / Docker 服务端，数据严格隔离；中英双语、浅/深色、应用内一键更新</sub>
    </td>
  </tr>
</table>

<p align="right"><a href="docs/guide/features.md">完整功能说明 →</a></p>

## 快速开始

<table>
  <tr>
    <td width="33%" align="center" valign="top">
      <img src="docs/images/platform-windows.webp" alt="Windows 桌面版" width="100%"><br>
      <b>Windows 桌面版</b><br>
      <sub>Windows 10 / 11 · x64 · 自带 mpv 播放器</sub><br><br>
      <a href="https://github.com/1010323691/AniNest/releases/latest"><img src="https://img.shields.io/badge/下载-安装包-e8578a?style=for-the-badge" alt="下载 Windows 安装包"></a><br>
      <sub><a href="docs/guide/windows.md">安装与使用说明</a></sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="docs/images/platform-macos.webp" alt="macOS 桌面版" width="100%"><br>
      <b>macOS 桌面版</b><br>
      <sub>Apple 芯片 · 自带 mpv（macOS 15+）</sub><br><br>
      <a href="https://github.com/1010323691/AniNest/releases/latest"><img src="https://img.shields.io/badge/下载-dmg-e8578a?style=for-the-badge" alt="下载 macOS dmg"></a><br>
      <sub><a href="docs/guide/getting-started.md#安装">安装注意事项</a></sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="docs/images/platform-nas.webp" alt="NAS / Docker 服务端版" width="100%"><br>
      <b>NAS / Docker 服务端版</b><br>
      <sub>群晖、绿联、威联通或任意 Docker 主机</sub><br><br>
      <code>docker compose up -d</code><br>
      <sub><a href="docs/guide/deploy.md">部署说明</a></sub>
    </td>
  </tr>
</table>

桌面版首次启动可先选择「本地一体模式」或「远程客户端模式」；本地模式随后引导你选择存放位置、添加资源站、检测网络，详见 [快速上手](docs/guide/getting-started.md)。

## 文档

<table>
  <tr>
    <td width="33%" align="center" valign="top">
      <img src="docs/images/section-guide.webp" alt="" width="100%"><br>
      <b>使用指南</b><br>
      <sub><a href="docs/guide/getting-started.md">快速上手</a> · <a href="docs/guide/features.md">功能详解</a><br><a href="docs/guide/subscription.md">追番与选种</a> · <a href="docs/guide/library.md">整理入库</a><br><a href="docs/guide/sources.md">资源站</a> · <a href="docs/guide/network.md">网络</a><br><a href="docs/guide/data.md">数据与备份</a> · <a href="docs/guide/faq.md">常见问题</a></sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="docs/images/section-deploy.webp" alt="" width="100%"><br>
      <b>部署</b><br>
      <sub><a href="docs/guide/deploy.md">NAS / Docker 部署</a><br><a href="docs/guide/windows.md">Windows 桌面版</a></sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="docs/images/section-dev.webp" alt="" width="100%"><br>
      <b>开发</b><br>
      <sub><a href="docs/dev/development.md">开发指南</a><br><a href="docs/dev/release.md">本机构建与发版</a><br><a href="docs/dev/roadmap.md">开发路线</a> · <a href="docs/dev/adr/">架构决策</a></sub>
    </td>
  </tr>
</table>

<p align="right"><a href="docs/README.md">文档首页 →</a></p>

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

**隐私：** AniNest 不收集任何用户数据，没有遥测。程序只会访问番剧资料与更新相关的公开服务、你自己添加的资源站和你配置的推送渠道，完整列表见 [网络与备用数据源](docs/guide/network.md#程序会访问哪些地址)。

## 鸣谢

| 项目 | 用途 |
| --- | --- |
| [libtorrent-rasterbar](https://github.com/arvidn/libtorrent) | BT 下载内核 |
| [mpv](https://mpv.io/) | 桌面版播放器（含 [FFmpeg](https://ffmpeg.org/)、[libass](https://github.com/libass/libass)） |
| [Tauri](https://tauri.app/) | 桌面应用框架 |
| [Bangumi 番组计划](https://bgm.tv/) | 番剧资料 API |
| [bangumi-data](https://github.com/bangumi-data/bangumi-data) | 放送时刻、完结时间、译名等补充数据（CC BY 4.0） |
| [AniSkip](https://api.aniskip.com) | 片头片尾时间 |

以及 Tokio、axum、SQLx、React、Vite 等众多开源库。第三方组件的许可证全文随安装包与 Docker 镜像分发，说明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 许可证

AniNest 以 [GNU 通用公共许可证第 3 版（GPL-3.0-only）](LICENSE) 发布：可以自由使用、修改和再分发；分发修改版本时须同样以 GPL-3.0 开源并保留版权与许可声明。随应用分发的第三方组件各自遵循其许可证。

<p align="center"><img src="docs/images/mascot-wave.webp" alt="吉祥物小巢" width="240"></p>

<p align="center"><sub>Made with ❤ for anime fans · 吉祥物「小巢」与 README 配图为本项目专门制作</sub></p>
