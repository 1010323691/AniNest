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
  <b>简体中文</b> · <a href="README.en.md">English</a>
</p>

<p>
  <a href="#快速开始">快速开始</a> ·
  <a href="#首次使用必做配置">首次配置</a> ·
  <a href="#功能">功能</a> ·
  <a href="#截图">截图</a> ·
  <a href="#配置与数据存放位置">配置存放位置</a> ·
  <a href="docs/deploy.md">部署方式</a> ·
  <a href="docs/roadmap.md">开发路线</a> ·
  <a href="#免责声明">免责声明</a>
</p>

</div>

**AniNest 番栖**是一款开源、本地优先的追番工具。从发现番剧、一键追番、自动下载、整理入库到播放，全部在一个应用里完成。桌面版跑在 Windows / macOS 上，服务端版部署到 NAS 或任意 Docker 主机，用浏览器访问。

<p align="center"><img src="docs/images/workflow.webp" alt="发现番剧 → 一键追番 → 自动下载 → 整理入库 → 原生播放" width="100%"></p>

> [!IMPORTANT]
> 装好后**必须先完成配置才能正常使用**，详见 [首次使用（必做配置）](#首次使用必做配置)：
> - **资源站（必需）**：AniNest **不内置任何资源站地址**，也不托管、不分发任何内容。没有添加资源站时只能浏览番剧，不会下载任何东西。在「设置 → 资源站」粘贴你自己的资源站链接，见 [资源站](#资源站)。
> - **备用数据源或代理（中国大陆必需）**：番剧资料来自 Bangumi 番组计划，中国大陆无法直连。不配置时发现、时间表、番剧详情都加载不出来。在「设置 → 高级设置 → 网络」选一个备用数据源或填写代理，见 [备用数据源](#备用数据源)。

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
    <td width="50%"><img src="docs/images/screenshot-library.webp" alt="媒体库"><p align="center"><sub>媒体库：整理好的番剧与占用空间，最近播放的排在前面</sub></p></td>
  </tr>
</table>

## 功能

| | |
| --- | --- |
| **发现番剧** | 每周放送时间表（按本地时间显示放送时刻、标出今天已更新的番）、当季与历史季度新番、按名称搜索；番剧资料来自 Bangumi 番组计划，放送时刻与完结时间来自 bangumi-data |
| **一键追番** | 自动检查新剧集：播出后几小时内检查得更勤，还没开播、已完结的放缓；从你添加的多个资源站搜索，结果去重合并，繁体标题、别名都能认出是同一部番 |
| **智能选版本** | 按简繁字幕、清晰度、修正版（v2）挑选，条件相同时保持同一字幕组、再选体积最小的，每集只下一个版本；新集出现后稍等片刻收集候选再选；可设置降级顺序（如没有 1080P 时依次用 720P、4K，没有简体时用繁体或生肉），首选版本出现后自动换回 |
| **不会下错** | 关键字结果会核对番名与集数范围，续作、剧场版、同名番不会误下；拿不准的只列出来，交给你决定 |
| **续作集号换算** | 按绝对集数发布的资源（例如第二季标成「13」）自动对上本季的第 1 集 |
| **自动洗版与换源** | 一周内未看的集出现更好的版本时自动替换；下载停滞（默认 10 分钟内进度增加不足 20%）时自动加下同一集的其他版本并行下载，只换成符合偏好的版本、每集只换一次；两个来源合为一个条目，哪个先下完留哪个；坏种会自动清理并换成其他版本 |
| **内嵌下载内核** | 内置 libtorrent，不需要另装下载软件；支持限速、同时下载数、做种与代理 |
| **整理入库** | 按 `番名 (年份)/Season 01/番名 - S01E01` 命名，续作放进第一季的同一个目录（`Season 02`、`Season 03`…，目录名不带「第二季」；分割放送的「第2部分」等与前半段同在一季，集号接着编），剧场版、OVA 等衍生作品放进该目录的 `Specials`，硬链接优先不占双份空间，Jellyfin、Emby、Plex 可直接识别；番剧目录里写入 `tvshow.nfo`（Bangumi 条目 ID，能确定时再写 TMDB ID）和 `.plexmatch`，媒体服务器按 ID 刮削；已有文件夹可原地导入 |
| **播放** | 桌面版用 mpv 独立窗口播放（硬件解码、断点续播、自动下一集）；网页版直接在浏览器播放，不支持的编码可复制链接交给 VLC、mpv、Infuse |
| **一套界面，三端可用** | 简体中文 / English，浅色 / 深色主题；桌面版支持开机自启和托盘，网页版支持访问密码 |

整理效果示例：

```text
Anime/
├── 葬送的芙莉莲 (2023)/
│   ├── Season 01/
│   │   ├── 葬送的芙莉莲 - S01E01.mkv
│   │   └── 葬送的芙莉莲 - S01E02.mkv
│   └── Season 02/
│       └── 葬送的芙莉莲 - S02E01.mkv
└── 学生会也有洞！ (2026)/
    └── Season 01/
        └── 学生会也有洞！ - S01E08.mkv
```

```text
[某字幕组] Sousou no Frieren S2 - 29 [1080p][CHS].mkv
                  ↓ 续作集号换算 + 统一命名
葬送的芙莉莲 (2023)/Season 02/葬送的芙莉莲 - S02E01.mkv
```

## 快速开始

<p align="center"><img src="docs/images/deploy.webp" alt="Windows、macOS 桌面版与 NAS / Docker 服务端版" width="100%"></p>

| 平台 | 形态 | 怎么用 |
| --- | --- | --- |
| Windows | 桌面版 | 从 [Releases](https://github.com/1010323691/AniNest/releases) 下载 `AniNest_<版本>_x64-setup.exe` 双击安装，详见 [Windows 部署](docs/windows.md) |
| macOS（Apple 芯片） | 桌面版 | 从 [Releases](https://github.com/1010323691/AniNest/releases) 下载 `AniNest_<版本>_aarch64.dmg`，拖进「应用程序」 |
| NAS / Docker | 服务端版 | `docker compose up -d`（镜像 `ghcr.io/1010323691/aninest`，自动更新），浏览器打开 `http://<主机地址>:8686` |

安装包附带 `.sha256` 校验文件。也可以从源码构建：桌面版需要 [Node.js](https://nodejs.org/) 20+、[Rust](https://rustup.rs/) 1.85+ 与 [Tauri 2 前置依赖](https://v2.tauri.app/start/prerequisites/)；Docker 部署只需要 Docker。

<details open>
<summary><b>NAS / Docker（推荐常开的机器）</b></summary>

适用于绿联、群晖、威联通等 NAS，或任意装了 Docker 的电脑。

```bash
git clone <仓库地址> && cd AniNest/deploy
cp .env.example .env    # 按需修改端口、访问密码、媒体目录
docker compose up -d
```

镜像从 GHCR 拉取（linux/amd64），自带的更新器每 6 小时检查一次新版本并自动更新，数据不受影响。三端都会自动更新：桌面版发现新版本会弹窗，一键安装。媒体目录的放法、从源码构建、与 Jellyfin 等媒体服务器的配合、不用 Docker 直接运行，见 [部署方式](docs/deploy.md)。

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

安装包在 `src-tauri/target/release/bundle/dmg/`。安装包未签名（从 Releases 下载的也一样），首次打开被拦截时，在应用上右键选「打开」。播放需要 mpv：从 mpv 官网下载 mpv.app 拖进「应用程序」，或执行 `brew install mpv`。

</details>

## 首次使用（必做配置）

AniNest 装好后不会自带任何资源，下面几项配置完才能正常使用：

| 步骤 | 位置 | 是否必需 | 不配置会怎样 |
| --- | --- | --- | --- |
| 1. 确认保存位置 | 设置 → 存储位置 | 建议确认 | 默认放在系统「视频」文件夹下的 `AniNest/Downloads`（下载）与 `AniNest/Anime`（媒体库）；服务端版由 `.env` 的 `MEDIA_DIR` 决定 |
| 2. 添加资源站 | 设置 → 资源站 | **必需** | 只能浏览番剧，追番后不会搜到、也不会下载任何资源。见 [资源站](#资源站) |
| 3. 配置网络 | 设置 → 高级设置 → 网络 | **中国大陆必需** | 连不上 Bangumi，发现、时间表、番剧详情都加载不出来。选一个「备用数据源」或填写代理，见 [备用数据源](#备用数据源) |
| 4. 开始追番 | 发现 | — | 找到想看的番点「追番」，之后的检查、下载、整理都会自动完成 |

所有设置都会自动保存在本机的数据目录里，位置见 [配置与数据存放位置](#配置与数据存放位置)。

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

## 备用数据源

番剧资料与封面来自 Bangumi 番组计划（`api.bgm.tv`、`lain.bgm.tv`），中国大陆无法直连。没有代理时，在「设置 → 高级设置 → 网络 → 备用数据源」选一项：

| 选项 | 说明 |
| --- | --- |
| 不使用（默认） | 只连官方；适合能直连 Bangumi 或已经填了代理的情况 |
| bgm.lat | 第三方反向代理（接口 `api.bgm.lat`，图片 `lain.bgm.lat`） |
| AniBT | 第三方反向代理（接口 `bgmapi.anibt.net`，图片 `bgmimg.anibt.net`） |
| 自定义 | 填写自建反向代理的接口地址与图片地址；图片地址需为 https，并与反代返回内容里的图片域名一致，留空则图片仍走官方 |

工作方式：

- **始终先试官方**：官方连不上或超时才改走备用源，之后 30 分钟内直接走备用源，不会每次都等官方超时；官方暂时出错（429、5xx）只这一次改走备用源；官方返回 4xx 说明请求本身有问题，不换源。
- **封面同步换源**：同一张封面官方加载失败、备用源成功后，本次运行内的封面都先走备用源。
- **只读取公开资料**：备用源只用来读取公开的番剧资料与封面，不发送任何账号信息。第三方反代由他人维护，可能随时失效；失效时换另一项，或改用代理。

能科学上网时，直接在同一页填写代理（支持 `http`、`https`、`socks5`，例如 `http://127.0.0.1:7890`）更稳定，代理同时作用于下载。

## 配置与数据存放位置

所有设置（含资源站、备用数据源、代理地址）、追番记录、下载任务和网络缓存都保存在本机的**数据目录**里，不会上传到任何地方：

| 平台 | 数据目录 |
| --- | --- |
| Windows | `%LOCALAPPDATA%\AniNest\`（即 `C:\Users\<用户名>\AppData\Local\AniNest\`） |
| macOS | `~/Library/Application Support/AniNest/` |
| NAS / Docker | 容器内 `/config`，对应宿主机上 `.env` 的 `CONFIG_DIR`（默认是 `deploy/config/`） |

设置环境变量 `ANINEST_DATA_DIR` 可以改用其他目录（便携模式）。桌面版在「设置 → 高级设置 → 诊断」可以直接打开数据目录与日志目录。

| 子目录 / 文件 | 内容 |
| --- | --- |
| `database/aninest.db` | SQLite 数据库：全部设置（含资源站、备用数据源）、追番、剧集、下载任务、观看进度、网络缓存 |
| `logs/` | 运行日志，排查问题时查看 |
| `runtime/` | 下载内核的种子与续传状态（`torrents/`）、播放器运行文件（`mpv/`） |
| `config/` | 服务端版的代理密码（`proxy-password`，仅属主可读）；桌面版为空 |

- **代理密码**不写进数据库：Windows 存在凭据管理器、macOS 存在钥匙串（条目名含 AniNest），服务端版存在上表的 `config/proxy-password`。
- **视频文件**不在数据目录里，而在「设置 → 存储位置」指定的下载目录与保存位置。
- **备份与迁移**：退出 AniNest 后复制整个数据目录即可；换电脑时放回同一位置（或用 `ANINEST_DATA_DIR` 指过去）。卸载应用不会删除数据目录，需要彻底清除时手动删掉它（Windows 详见 [卸载](docs/windows.md#卸载)）。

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

**隐私：** AniNest 不收集任何用户数据，没有遥测。程序只会访问 Bangumi 番组计划、bangumi-data 的数据文件（经 jsDelivr 或 GitHub 获取，不附带任何个人信息）、你自己添加的资源站，以及你启用的备用数据源（只读取公开的番剧资料与封面）。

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
