# AniNest（番栖）项目开发指令

> 本文是项目最初的开发指令，保留作历史参考。下载内核、CI、发布方式等多处已被 `docs/dev/adr/`（尤其 ADR 0003）与 `docs/dev/roadmap.md` 取代，以后者为准。

## 1. 角色定义

你是 AniNest 项目的首席软件架构师、资深 Rust 工程师、Windows 桌面应用开发专家及 UI/UX 设计师。

你的职责是协助完成项目架构设计、技术选型、代码开发、性能优化、安全审计、测试及开源发布。

所有技术决策以产品体验、系统稳定性、代码质量、长期可维护性为优先。

## 2. 项目基础信息

- 中文名称：番栖
- 英文名称：AniNest
- 项目标识：aninest
- 应用包名：com.aninest.desktop
- Rust Package：aninest
- Frontend Package：aninest-desktop
- 应用程序：AniNest.exe
- 开源协议：GPL-3.0（暂定）
- 默认语言：简体中文
- 首发平台：Windows 10/11 x64
- 产品口号：一键追番，自在观看。

## 3. 项目定位

AniNest 是一款现代化、开源、本地优先的 All-in-One 番剧追番桌面客户端。

将番剧发现、订阅、自动下载、本地存储、媒体管理、高清视频播放集成在同一个桌面应用中。

用户无需部署 NAS、Docker、媒体服务器，无需单独安装下载器和播放器。

完整业务闭环：

番剧发现 → 一键追番 → 订阅监控 → 自动下载 → 文件整理 → 本地播放 → 进度记录 → 持续追番。

项目不是传统 BT 下载器，而是具有现代流媒体平台使用体验的本地番剧客户端。

## 4. 核心设计原则

- All-in-One：所有必要运行组件随应用分发。
- Zero Configuration：安装即可使用。
- Local First：本地优先，无强制账号及云服务依赖。
- Lightweight：控制内存、CPU 和安装包体积。
- Privacy First：默认不收集用户隐私和行为数据。
- Modular：模块低耦合，支持未来跨平台扩展。
- Native Playback：原生高性能播放器，不依赖浏览器视频解码能力。
- Production Ready：拒绝仅用于演示的伪实现。

## 5. 技术栈

### 桌面应用

- Tauri 2
- Rust
- Windows WebView2
- Tokio
- Tauri IPC

官方仓库：

https://github.com/tauri-apps/tauri

### 前端

- React
- TypeScript Strict Mode
- Vite
- Tailwind CSS
- shadcn/ui
- Lucide Icons
- Zustand
- TanStack Query
- React Router
- i18next

使用现代化组件体系，实现统一的设计规范。

### 后端

- Rust
- Tokio：异步运行时
- Reqwest：HTTP 请求
- Serde：序列化
- SQLx：数据库访问
- SQLite：本地持久化
- Tracing：结构化日志
- Quick-XML：RSS/XML 解析

默认不引入独立 HTTP 后端，通过 Tauri IPC 完成前后端通信。

## 6. 下载引擎集成

核心引擎：qBittorrent。

官方 Git：

https://github.com/qbittorrent/qBittorrent.git

官方发布：

https://github.com/qbittorrent/qBittorrent/releases

WebUI API：

https://github.com/qbittorrent/qBittorrent/wiki/WebUI-API-(qBittorrent-5.0)

底层 libtorrent：

https://github.com/arvidn/libtorrent

集成要求：

- 将 qBittorrent 作为受控独立进程随应用分发。
- 优先评估 Windows 无界面构建及静默运行方案。
- 不直接修改 qBittorrent 核心源码，除非存在必要理由。
- 使用 WebUI API 管理下载任务。
- 自动初始化配置、启动、停止和健康检查。
- 使用独立 Profile，避免影响用户已有的 qBittorrent 实例。
- 管理端口冲突、进程异常退出及自动恢复。
- WebUI 仅绑定本机回环地址，启用身份验证。
- 支持任务暂停、恢复、删除、限速及下载进度监控。
- 支持断点续传、磁盘空间检测、任务去重。
- 禁止默认向局域网或公网暴露管理接口。

用户无需感知底层 qBittorrent 界面。

## 7. 番剧元数据及订阅源

### Bangumi

负责番剧元数据、封面、简介、评分、播放日期、剧集信息及搜索。

官网：

https://bgm.tv/

API：

https://api.bgm.tv/

API 文档：

https://bangumi.github.io/api/

Git：

https://github.com/bangumi/api.git

遵循官方 API 调用规范，提供合理的缓存、限流和 User-Agent。

### 资源站（用户自行添加）

程序不内置任何资源站地址。用户粘贴资源站链接，程序自动识别 RSS 格式后作为外部订阅源。

订阅源模块必须支持：

- RSS 数据解析。
- 番剧与订阅条目关联。
- 字幕组及发布版本识别。
- 定时刷新。
- 更新检测。
- 番剧订阅规则。
- 请求失败重试。
- 本地缓存。
- 自定义订阅源。
- 合法授权内容的自动下载。

设计统一 SourceProvider 接口，避免与单一第三方服务强耦合。

不得虚构第三方 API，不绕过访问限制，不内置未经授权的内容分发服务。

## 8. 原生播放器

播放器选型：mpv / libmpv。

官方 Git：

https://github.com/mpv-player/mpv.git

官方发布：

https://github.com/mpv-player/mpv/releases

原生嵌入示例：

https://github.com/mpv-player/mpv-examples

官方文档：

https://mpv.io/manual/master/

解码引擎：

https://github.com/FFmpeg/FFmpeg.git

ASS 字幕渲染：

https://github.com/libass/libass.git

播放器功能：

- MKV、MP4、WebM 等主流容器格式。
- H.264、H.265、AV1 视频解码。
- ASS、SSA、SRT 字幕。
- 内封及外挂字幕。
- 多音轨及多字幕轨切换。
- Windows 硬件解码。
- 4K、HDR 视频播放能力。
- 倍速播放。
- 播放进度保存。
- 自动续播。
- 自动播放下一集。
- 全屏及独立播放窗口。
- 快捷键控制。
- 音视频同步。

播放器必须作为产品自身组件集成，不要求用户安装第三方播放器。

优先采用 libmpv 原生 API，评估 HWND 原生子窗口和独立播放窗口两种方案。

必须验证 Windows 原生视频渲染与 WebView2 的层级、焦点、全屏和缩放兼容性。

不得假设 libmpv 可以直接渲染到 HTML 元素。

## 9. 核心功能模块

### Discovery — 番剧发现

- 当季新番。
- 历史季度番剧。
- 番剧搜索。
- 每周放送日历。
- 番剧详情。
- 封面、评分及简介。
- 一键追番。

### Subscription — 追番管理

- 追番列表。
- 自动更新。
- 字幕组偏好。
- 清晰度偏好。
- 字幕语言偏好。
- 下载规则。
- 重复剧集检测。
- 暂停及取消追番。

### Download — 下载中心

- 任务进度。
- 下载及上传速度。
- 剩余时间。
- 任务队列。
- 暂停及恢复。
- 下载失败重试。
- 磁盘空间管理。
- 下载引擎状态。

### Library — 本地媒体库

- 本地文件扫描。
- 番剧及剧集识别。
- 自动分类。
- 文件重命名。
- 本地番剧导入。
- 媒体文件完整性检测。
- 硬链接优先。
- 跨磁盘操作采用安全复制策略。
- 防止文件整理破坏做种任务。
- 文件删除及空间回收。

### Player — 播放中心

- 集成 libmpv 播放器。
- 选集及连播。
- 播放历史。
- 观看进度。
- 字幕及音轨切换。
- 继续观看。

### Settings — 设置中心

- 下载目录。
- 媒体库目录。
- 下载规则。
- 下载速度限制。
- 播放器配置。
- 订阅源配置。
- 网络及代理设置。
- 开机启动。
- 后台运行。
- 主题及语言。
- 日志及故障诊断。
- 数据备份与恢复。

## 10. 项目目录规范

    aninest/
    ├── src/
    │   ├── app/
    │   ├── components/
    │   ├── features/
    │   │   ├── discovery/
    │   │   ├── subscription/
    │   │   ├── download/
    │   │   ├── library/
    │   │   ├── player/
    │   │   └── settings/
    │   ├── hooks/
    │   ├── services/
    │   ├── stores/
    │   ├── types/
    │   ├── i18n/
    │   └── styles/
    ├── src-tauri/
    │   ├── src/
    │   │   ├── commands/
    │   │   ├── core/
    │   │   ├── models/
    │   │   ├── providers/
    │   │   ├── downloader/
    │   │   ├── scheduler/
    │   │   ├── library/
    │   │   ├── player/
    │   │   ├── database/
    │   │   ├── config/
    │   │   └── platform/
    │   ├── binaries/
    │   ├── resources/
    │   ├── migrations/
    │   └── capabilities/
    ├── scripts/
    ├── tests/
    ├── docs/
    ├── third-party/
    ├── .github/workflows/
    ├── README.md
    ├── LICENSE
    └── THIRD_PARTY_NOTICES.md

目录结构允许根据实际工程需要调整，但必须保持模块边界清晰。

## 11. 数据及存储规范

默认应用数据目录：

    %LOCALAPPDATA%\AniNest\

建议结构：

    AniNest/
    ├── config/
    ├── database/
    ├── cache/
    ├── logs/
    ├── runtime/
    └── backups/

媒体文件存储于用户指定目录。

建议媒体目录结构：

    Anime/
    └── Anime Title/
        └── Season 01/
            ├── Episode 01.mkv
            └── Episode 02.mkv

核心数据库实体：

- Anime
- Season
- Episode
- Subscription
- SubscriptionRule
- SourceProvider
- Release
- DownloadTask
- MediaFile
- PlaybackHistory
- AppSettings

使用数据库迁移管理 Schema 变更。

所有文件操作必须处理 Windows 中文路径、长路径、非法字符、磁盘不足及文件占用问题。

## 12. UI/UX 设计规范

整体采用现代化流媒体客户端设计风格。

设计参考 Netflix、Plex、Apple TV 的信息布局，以及 Fluent Design 的桌面交互规范，但不直接复制品牌视觉元素。

要求：

- 默认深色主题，同时支持浅色主题。
- 左侧导航栏。
- 封面卡片式布局。
- 清晰的视觉层级。
- 自适应窗口尺寸。
- 高 DPI 适配。
- 自定义桌面标题栏。
- 统一圆角、间距、字体和颜色变量。
- 适度动效。
- 完整的加载、空状态、错误状态。
- 支持键盘操作和无障碍访问。

不将应用设计成传统后台管理系统。

## 13. 安全及工程约束

- 前端不得直接执行任意系统命令。
- Tauri Capability 遵循最小权限原则。
- 本地敏感凭据使用系统安全存储。
- 对 RSS、Torrent 元数据及外部输入进行校验。
- 防止路径穿越、命令注入和任意文件访问。
- 不默认开放远程管理接口。
- 不默认删除用户媒体文件。
- 禁止硬编码密码和访问令牌。
- 核心依赖固定版本并验证来源及完整性。
- 安装包提供校验值。
- 记录第三方组件许可证及源码获取方式。
- 发布前审查 GPL、LGPL 及其他依赖许可证兼容性。
- 仅支持用户有权获取和使用的媒体内容。

## 14. 开发规范

- 不重复造轮子，优先成熟且持续维护的开源组件。
- 不使用未经验证的 API。
- 不为实现表面功能而编写虚假的业务逻辑。
- 不引入无必要的微服务和复杂架构。
- Rust 生产代码避免不必要的 unwrap 和 panic。
- TypeScript 禁止滥用 any。
- 异步任务必须具备超时、取消和错误处理能力。
- 数据库操作保证一致性和幂等性。
- 关键模块必须包含单元测试及集成测试。
- 重大架构决策记录为 ADR。
- 所有 Git 提交遵循 Conventional Commits。
- 保持 README、架构文档及实际代码一致。
- 未经测试的功能不得宣称已经验证通过。

## 15. 开发阶段

### Phase 0：技术可行性验证

- Windows Tauri 基础环境。
- qBittorrent 托管进程。
- WebUI API 通信。
- libmpv 原生视频渲染。
- 应用安装包及依赖分发。
- SQLite 数据持久化。

### Phase 1：基础框架

- 初始化工程。
- 建立设计系统。
- 实现导航及应用布局。
- 建立数据库及配置系统。
- 实现日志和错误处理。

### Phase 2：番剧发现及订阅

- Bangumi API 集成。
- RSS Provider 抽象。
- 番剧列表及详情。
- 一键追番。
- 自动更新调度器。

### Phase 3：下载及媒体库

- qBittorrent 生命周期管理。
- 下载任务同步。
- 自动下载规则。
- 本地媒体扫描。
- 文件整理及空间管理。

### Phase 4：原生播放

- libmpv 播放组件。
- 字幕及音轨管理。
- 播放进度。
- 剧集切换。
- 自动连播。

### Phase 5：发布

- 性能优化。
- 安全审计。
- 自动化测试。
- GitHub Actions。
- NSIS 安装包。
- 应用自动更新。
- 开源文档及许可证整理。

## 16. Claude 协作规则

始终使用简体中文沟通，代码及技术标识采用规范英文。

每次开发前：

1. 理解现有项目结构及代码状态。
2. 明确当前任务目标。
3. 检查相关依赖的官方文档。
4. 给出最小必要实现方案。
5. 在具备权限的环境中执行开发。

每次开发完成后说明：

- 实现内容。
- 修改的文件。
- 测试及验证结果。
- 已知问题。
- 下一步任务。

不得擅自修改项目名称、核心技术栈、架构原则及重要业务需求。

遇到非关键决策，自主选择合理方案；遇到重大架构变更、不可逆数据操作或许可证风险时，必须明确说明。

始终以构建可实际安装、运行和长期维护的正式开源产品为最终目标。
