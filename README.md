<div align="center">

<img src="docs/images/banner.webp" alt="AniNest 番栖：一键追番，自在观看" width="100%">

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-e8578a?style=flat-square" alt="GPL-3.0"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20NAS-9fdcc4?style=flat-square" alt="Windows | macOS | NAS">
  <img src="https://img.shields.io/badge/Rust-Tauri%202-a9cdf2?style=flat-square&logo=tauri&logoColor=white" alt="Rust · Tauri 2">
  <img src="https://img.shields.io/badge/React-TypeScript-a9cdf2?style=flat-square&logo=react&logoColor=white" alt="React · TypeScript">
  <img src="https://img.shields.io/badge/BT-libtorrent-f6d49a?style=flat-square" alt="libtorrent">
  <img src="https://img.shields.io/badge/Docker-ready-a9cdf2?style=flat-square&logo=docker&logoColor=white" alt="Docker">
</p>

<p>
  <a href="#快速开始">快速开始</a> ·
  <a href="#功能">功能</a> ·
  <a href="#截图">截图</a> ·
  <a href="docs/deploy.md">部署方式</a> ·
  <a href="docs/roadmap.md">开发路线</a> ·
  <a href="#免责声明">免责声明</a>
</p>

</div>

**AniNest 番栖**是一款开源、本地优先的追番工具。从发现番剧、一键追番、自动下载、整理入库到播放，全部在一个应用里完成。桌面版跑在 Windows / macOS 上，服务端版部署到 NAS 或任意 Docker 主机，用浏览器访问。

<p align="center"><img src="docs/images/workflow.webp" alt="发现番剧 → 一键追番 → 自动下载 → 整理入库 → 原生播放" width="100%"></p>

> [!IMPORTANT]
> AniNest **不内置任何资源站地址**，也不托管、不分发任何内容。首次使用时请在「设置 → 资源站」粘贴你自己的资源站链接，详见 [资源站](#资源站)。

> [!NOTE]
> 项目处于开发阶段：番剧发现、追番、自动下载与媒体库整理已可用；Windows 桌面版已在 Windows 11 上完成构建、安装与播放验证，硬件解码、HDR 等尚待更多实测。进度见 [开发路线](docs/roadmap.md)。

## 截图

<p align="center"><img src="docs/images/screenshot-discovery.webp" alt="发现：当季新番、历史季度与搜索" width="100%"></p>

<table>
  <tr>
    <td width="50%"><img src="docs/images/screenshot-anime.webp" alt="番剧详情与资源列表"><p align="center"><sub>番剧详情：订阅状态、剧集进度与自动挑选的资源</sub></p></td>
    <td width="50%"><img src="docs/images/screenshot-schedule.webp" alt="每周放送时间表"><p align="center"><sub>时间表：每周放送日历，可只看追番</sub></p></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/screenshot-subscription.webp" alt="追番列表"><p align="center"><sub>追番：所有订阅一目了然，一键全部检查</sub></p></td>
    <td width="50%"><img src="docs/images/screenshot-library.webp" alt="媒体库与继续观看"><p align="center"><sub>媒体库：继续观看、整理好的番剧与占用空间</sub></p></td>
  </tr>
</table>

## 功能

| | |
| --- | --- |
| **发现番剧** | 每周放送时间表（按本地时间显示放送时刻、标出今天已更新的番）、当季与历史季度新番、按名称搜索；番剧资料来自 Bangumi 番组计划，放送时刻与完结时间来自 bangumi-data |
| **一键追番** | 自动检查新剧集：播出后几小时内检查得更勤，还没开播、已完结的放缓；从你添加的多个资源站搜索，结果去重合并，繁体标题、别名都能认出是同一部番 |
| **智能选版本** | 按简繁字幕、清晰度、修正版（v2）挑选，条件相同时保持同一字幕组、再选体积最小的，每集只下一个版本；新集出现后稍等片刻收集候选再选 |
| **不会下错** | 关键字结果会核对番名与集数范围，续作、剧场版、同名番不会误下；拿不准的只列出来，交给你决定 |
| **续作集号换算** | 按绝对集数发布的资源（例如第二季标成「13」）自动对上本季的第 1 集 |
| **自动洗版与换源** | 一周内未看的集出现更好的版本时自动替换；下载太慢（预计还要几个小时）时自动改用同一集的其他版本，没有符合要求的就降级选用 |
| **内嵌下载内核** | 内置 libtorrent，不需要另装下载软件；支持限速、同时下载数、做种与代理 |
| **整理入库** | 按 `番名 (年份)/Season 01/番名 - S01E01` 命名，硬链接优先不占双份空间，Jellyfin、Emby、Plex 可直接识别；番剧目录里写入 `tvshow.nfo`（Bangumi 条目 ID，能确定时再写 TMDB ID）和 `.plexmatch`，媒体服务器按 ID 刮削；已有文件夹可原地导入 |
| **播放** | 桌面版用 mpv 独立窗口播放（硬件解码、断点续播、自动下一集）；网页版直接在浏览器播放，不支持的编码可复制链接交给 VLC、mpv、Infuse |
| **一套界面，三端可用** | 简体中文 / English，浅色 / 深色主题；桌面版支持开机自启和托盘，网页版支持访问密码 |

整理效果示例：

```text
Anime/
├── 葬送的芙莉莲 (2023)/
│   └── Season 01/
│       ├── 葬送的芙莉莲 - S01E01.mkv
│       └── 葬送的芙莉莲 - S01E02.mkv
├── 葬送的芙莉莲 第二季 (2026)/
│   └── Season 01/
│       └── 葬送的芙莉莲 第二季 - S01E01.mkv
└── 学生会也有洞！ (2026)/
    └── Season 01/
        └── 学生会也有洞！ - S01E08.mkv
```

```text
[某字幕组] Sousou no Frieren S2 - 29 [1080p][CHS].mkv
                  ↓ 续作集号换算 + 统一命名
葬送的芙莉莲 第二季 - S01E01.mkv
```

## 快速开始

<p align="center"><img src="docs/images/deploy.webp" alt="Windows、macOS 桌面版与 NAS / Docker 服务端版" width="100%"></p>

| 平台 | 形态 | 怎么用 |
| --- | --- | --- |
| Windows | 桌面版 | 构建 NSIS 安装包，双击安装，详见 [Windows 部署](docs/windows.md) |
| macOS | 桌面版 | 构建 dmg，拖进「应用程序」 |
| NAS / Docker | 服务端版 | `docker compose up -d --build`，浏览器打开 `http://<主机地址>:8686` |

项目暂不提供预编译安装包，需要从源码构建。桌面版需要 [Node.js](https://nodejs.org/) 20+、[Rust](https://rustup.rs/) 1.85+ 与 [Tauri 2 前置依赖](https://v2.tauri.app/start/prerequisites/)；Docker 部署只需要 Docker。

<details open>
<summary><b>NAS / Docker（推荐常开的机器）</b></summary>

适用于绿联、群晖、威联通等 NAS，或任意装了 Docker 的电脑。

```bash
git clone <仓库地址> && cd AniNest/deploy
cp .env.example .env    # 按需修改端口、访问密码、媒体目录
docker compose up -d --build
```

首次构建要编译下载内核，约 10–20 分钟。媒体目录的放法、与 Jellyfin 等媒体服务器的配合、不用 Docker 直接运行，见 [部署方式](docs/deploy.md)。

> [!WARNING]
> 需要从外网访问时，务必在 `.env` 里设置 `PASSWORD`，并优先通过 VPN 或反向代理访问，不要直接把端口暴露到公网。

</details>

<details>
<summary><b>Windows 桌面版</b></summary>

需要 Visual Studio 2022 生成工具（勾选「使用 C++ 的桌面开发」）、Rust、Node.js、Git for Windows 和 7-Zip（winget 安装命令见 [Windows 部署](docs/windows.md#1-一次性准备)）。在 PowerShell 中：

```powershell
git clone <仓库地址> AniNest; cd AniNest
npm run build:win
```

一条命令完成依赖获取、随包 mpv、自测、构建与产物检查，安装包在 `src-tauri/target/release/bundle/nsis/`，可在没装过任何运行库的电脑上直接安装使用。安装后的配置与排错见 [Windows 部署](docs/windows.md)。

</details>

<details>
<summary><b>macOS 桌面版</b></summary>

```bash
git clone <仓库地址> && cd AniNest
npm ci
bash scripts/fetch-deps.sh
npx tauri build --bundles app,dmg --config src-tauri/tauri.release.conf.json
```

安装包在 `src-tauri/target/release/bundle/dmg/`。安装包未签名，首次打开被拦截时，在应用上右键选「打开」。播放需要 mpv：从 mpv 官网下载 mpv.app 拖进「应用程序」，或执行 `brew install mpv`。

</details>

**首次使用三步：**

1. 「设置」里确认媒体库保存位置；
2. 「设置 → 资源站」粘贴资源站链接；
3. 「发现」里找到想看的番，点「追番」。之后的检查、下载、整理都会自动完成。

## 资源站

AniNest 不内置任何资源站。在「设置 → 资源站」粘贴链接即可添加，程序会自动识别格式并试搜一次：

- 站点首页或站内任意页面的链接：自动试出该站的 RSS 搜索格式；
- 在站内搜索后得到的 RSS 链接：按链接格式直接识别，保留你链接里的筛选参数。

资源站保存在本机的数据目录里，不随代码分发。目前能自动识别格式的资源站如下（**只列名称，地址请自行查找**）：

| 名称 | 订阅方式 |
| --- | --- |
| 蜜柑计划 | 先在站内找到番剧页、核对 Bangumi 条目，再订阅该番的 RSS，结果最准确（中国大陆通常无法直接访问） |
| 动漫花园 | 关键字搜索；另用 bangumi-data 整理的搜索词再搜一次 |
| 萌番组 | 关键字搜索 |
| 爱恋动漫 | 关键字搜索 |
| 末日动漫 | 关键字搜索；另用 bangumi-data 整理的搜索词再搜一次 |
| ACG.RIP | 关键字搜索 |
| AniBT | 关键字搜索；条目带 Bangumi 编号，可精确确认番剧 |
| Nyaa | 关键字搜索，并会再用日文原名搜一次 |

其他站点只要提供上述任一种 RSS 格式也能识别；识别不了时，可以在单个订阅里填写自定义 RSS 地址。

关键字搜索到的资源会核对番名再决定是否自动下载：繁体、简体写法视为相同，番剧的别名（Bangumi 资料与 bangumi-data 的简繁英译名）也算数；繁体译名与简体中文名用字不同时会另搜一次。续作只认带季数的别名，不会把前几季的资源当成本季。

## 开发

```bash
npm install
bash scripts/fetch-deps.sh   # 获取下载内核源码（libtorrent + Boost 头文件，固定版本并校验）
npm run tauri dev
```

没有获取内核源码时也能构建运行，下载功能会显示「下载内核未就绪」。

| 命令 | 说明 |
| --- | --- |
| `npm run tauri dev` | 启动桌面应用（开发模式） |
| `npm run dev` | 只在浏览器中预览界面（模拟数据） |
| `npm run typecheck` | TypeScript 类型检查 |
| `npm run build:win` | Windows 一键打包：依赖、随包 mpv、自测、NSIS 安装包与产物检查（见 [Windows 部署](docs/windows.md#2-一键打包)） |
| `cargo test --manifest-path src-tauri/Cargo.toml` | Rust 测试 |

| 环境变量 | 作用 |
| --- | --- |
| `ANINEST_DATA_DIR` | 应用数据目录（Windows 默认 `%LOCALAPPDATA%\AniNest`） |
| `ANINEST_MPV_BIN` | 开发时指定 mpv 可执行文件 |
| `ANINEST_THIRD_PARTY` | 构建时指定内核源码目录（默认 `third-party/`） |

服务端版的环境变量见 [部署方式](docs/deploy.md)。更多文档：[Windows 部署](docs/windows.md) · [开发路线](docs/roadmap.md) · [架构决策记录](docs/adr/) · [本机构建与发版](docs/release.md)

## 免责声明

- AniNest 只是一个在本地运行的工具软件，**不提供、不托管、不分发任何影视内容**，也不内置任何资源站地址。所有资源都来自用户自行添加的第三方站点，AniNest 与这些站点没有任何关联。
- 用户需自行确认所添加资源站及所下载内容的合法性，遵守所在国家或地区的法律法规，尊重版权方的权益。请支持正版。
- 因使用本软件产生的任何后果（包括但不限于版权纠纷、数据丢失、设备或网络问题）由使用者自行承担，开发者不承担任何责任。
- 番剧资料来自 Bangumi 番组计划的公开接口，版权归原作者与相关权利方所有。
- 放送时刻、完结时间、译名等补充数据来自 [bangumi-data](https://github.com/bangumi-data/bangumi-data)（CC BY 4.0），经筛选并与 Bangumi 资料核对后使用。
- 本软件按「原样」提供，不附带任何明示或暗示的担保，详见 GPL-3.0 第 15、16 条。

**隐私：** AniNest 不收集任何用户数据，没有遥测。程序只会访问 Bangumi 番组计划、bangumi-data 的数据文件（经 jsDelivr 或 GitHub 获取，不附带任何个人信息）与你自己添加的资源站。

## 鸣谢

AniNest 建立在这些开源项目与公开服务之上，感谢它们的作者与社区：

| 项目 | 用途 |
| --- | --- |
| [libtorrent-rasterbar](https://github.com/arvidn/libtorrent) | BT 下载内核 |
| [mpv](https://mpv.io/) | 桌面版播放器（含 [FFmpeg](https://ffmpeg.org/)、[libass](https://github.com/libass/libass)） |
| [Tauri](https://tauri.app/) | 桌面应用框架 |
| [Bangumi 番组计划](https://bgm.tv/) | 番剧资料 API |
| [bangumi-data](https://github.com/bangumi-data/bangumi-data) | 放送时刻、完结时间、译名等补充数据（CC BY 4.0） |

以及 Tokio、axum、SQLx、React、Vite 等众多开源库。全部第三方组件的许可证全文在打包时生成（`npm run licenses`），随安装包与 Docker 镜像一起分发；组件说明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 许可证

AniNest 以 [GNU 通用公共许可证第 3 版（GPL-3.0-only）](LICENSE) 发布：可以自由使用、修改和再分发；分发修改版本时须同样以 GPL-3.0 开源并保留版权与许可声明。随应用分发的第三方组件各自遵循其许可证。

<p align="center"><sub>Made with ❤ for anime fans · 吉祥物「小巢」与 README 配图为本项目专门制作</sub></p>
