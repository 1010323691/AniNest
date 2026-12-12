# ADR 0009：桌面端双运行模式与 Docker 远程服务支持

> 后续演进见 [ADR 0010](0010-online-playback.md)。桌面本地与远程决定业务宿主，资源库与在线追番决定工作方式。当前播放路径见[播放器与兼容性](../../guide/online.md#平台限制)。

- **状态**：已采纳
- **日期**：2026-12-07

## 背景

用户常在家庭 NAS / Docker 上常驻运行 `aninest-server` 执行 7×24 追番下载与媒体库管理，同时在 Windows 与 macOS 上使用桌面客户端。原有桌面版无条件启动本地 SQLite、libtorrent、订阅调度器与本机媒体服务，无法作为轻量客户端直接连接 Docker 服务端。

## 决策

### 1. 双运行模式与引导配置（`app-mode.json`）

- 桌面端启动时通过 `src-tauri/src/core/mode.rs` 读取 `<data_root>/app-mode.json`，决定进入三种运行态之一：
  - **Local Mode（本地一体模式）**：完整启动本地 `Host`、libtorrent、调度器、本机媒体服务与 mpv。
  - **Remote Mode（远程客户端模式）**：不初始化 `AppState`、不打开本地 `database/aninest.db`、不启动 libtorrent 或任何后台调度任务；仅启动 `RemoteClient`、SSE 桥接协程与本机媒体流代理。
  - **Pending（首次启动待选择）**：全新安装且不存在旧库时进入，不提前创建本地数据库，由前端引导选择模式。
- **老用户向后兼容**：若 `app-mode.json` 不存在但 `<data_root>/database/aninest.db` 已存在，自动默认为 `Local Mode` 并生成引导配置，原有配置、数据库与媒体文件完全保留。

### 2. 配置、数据、凭据与路径的严格隔离

- **数据目录隔离**：本地业务数据沿用 `<data_root>/{database,config,cache,logs,runtime,backups}`；远程客户端专属日志与临时缓存独立存放在 `<data_root>/remote/{logs,cache,runtime}`。
- **凭据命名空间隔离**：远程会话令牌（`aninest_session`）按连接配置 ID 存入系统钥匙串（`remote:<profile_id>:session`），不保存明文密码，与本地凭据（`proxy-password`、`notification-secrets`）隔离；删除连接配置时同步清除钥匙串条目。
- **本地路径安全校验（`src-tauri/src/core/path_guard.rs`）**：在本地模式保存存储目录及导入文件夹前，经 `canonicalize` 解析符号链接后强制校验底层文件系统归属——Windows 拒绝 UNC 与 `DRIVE_REMOTE`，macOS 通过 `statfs` 拒绝非 `MNT_LOCAL` 及 SMB/NFS/AFP/WebDAV/FUSE 挂载卷，同时禁止指向 `<data_root>/remote` 或容器虚拟路径。
- **远程路径隔离**：远程模式后端拒绝 `pick_directory` 及本地业务目录的 `open_location`，前端统一复用 `DirectoryPickerHost` 调用服务端 `list_dirs`。

### 3. Rust 代理转发与重启切换策略

- **远程通信与媒体代理**：所有业务命令经 Rust `RemoteClient`（强制 `rustls` TLS 证书校验，不绕过）转发到服务端 `POST /api/invoke/{cmd}`；后台 SSE 订阅 `GET /api/events` 桥接为 Tauri 事件；`127.0.0.1` 轻量流式媒体代理透传 `/api/media/*`、HLS 与字幕/字体并注入会话 Cookie，无需放宽 WebView CSP。
- **模式切换生命周期**：切换前检查本地活跃下载/整理任务并提醒确认；随后优雅关闭当前运行态（本地 `Host::shutdown()` 或远程 `CancellationToken::cancel()`）、原子写入 `app-mode.json`（保留 `.bak` 以便回滚），最后通过 `app.restart()` 重启进程，确保全局日志句柄、libtorrent、SQLite、SSE 与前端内存状态 100% 清理、零跨模式污染。
- **故障不降级**：远程连接断网、超时、401 或版本不兼容时展示明确状态与恢复操作，绝不自动回退到本地模式或启动本地业务任务。
