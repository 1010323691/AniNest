# ADR 0003：内嵌 libtorrent-rasterbar 作为下载内核

- 状态：已接受并实施（2026-12-03，用户决定）
- 取代：最初「qBittorrent 托管进程 + WebUI API」方案

## 背景

`plan.md` 原计划把 qBittorrent 作为受控独立进程，通过 WebUI API 管理。调研发现：

- qBittorrent 官方不提供 Windows 版 qbittorrent-nox，只能托管 GUI 版并设法隐藏窗口，静默运行不可控。
- 外挂进程带来端口、鉴权、进程守护、残留进程等一整套额外复杂度。

用户决定：不外挂 qBittorrent 进程，把下载核心直接集成进应用。

## 决策

1. 内嵌 **libtorrent-rasterbar 2.0.16**（qBittorrent 使用的同一个 BitTorrent 内核，BSD-3-Clause），不引入 qBittorrent 本体（GPL、依赖 Qt）。
2. 通过自写的 **cxx** 桥接暴露最小 API（`src-tauri/native/lt/bridge.{h,cpp}` + `src-tauri/src/downloader/lt/ffi.rs`）：会话创建、添加种子（.torrent 字节或磁力）、查询状态与文件、暂停/恢复/删除、设置、事件泵、断点保存。C++ 只与 `lt::session` 交互，文件读写全部在 Rust 侧完成，避免各平台路径编码差异。
3. 会话参数参考 qBittorrent 默认值：多 tracker 层级同时汇报、连接数上限 500、DHT/LSD/UPnP/NAT-PMP 开启；同时下载数取自设置，做种数与总活跃数不限。与 qBittorrent 不同，慢速任务也占同时下载名额（否则慢种子不受限制、设置形同虚设），超出名额的任务在下载页显示为「排队中」。为免坏种长期占着名额，应用层另做「等待资源」：占着名额下载满 5 分钟、下载不足 1 MiB 的任务移出自动队列（不占名额，照常连 tracker / DHT 找资源，排在后面的任务立即开始），下载页显示为「等待资源」；之后 1 分钟内下载达到 1 MiB、且同时下载数有空位时回到队列最前（没有空位时照常在后台下载，不挤掉正在下载的任务），暂停、完成或出错时清除。它与停滞换源各自计时、互不影响；做种不设上限，避免没人下载的做种任务占满名额、让后完成的任务停止上传。
4. 断点续传：任务添加、取得元数据、下载完成、暂停时以及每 60 秒保存有变化的 resume data 到 `<数据目录>/runtime/torrents/<hash>.fastresume`，退出时暂停会话并等待全部写盘（最多 10 秒），启动时恢复。任务标签存于同目录 `tags.json`。
5. 构建：
   - 源码不入库，由 `scripts/fetch-deps.sh` 获取：libtorrent 固定标签与提交哈希，Boost 1.89 只取头文件并校验 SHA-256。
   - 由 `build.rs` 通过 `cc` crate 直接编译 libtorrent 源码为静态库（不依赖 CMake/Ninja/Boost 构建系统，MSVC 与 clang 同一套流程），按源码版本与编译选项缓存。
   - 不链接 OpenSSL：哈希使用系统库（macOS CommonCrypto、Windows CNG），协议加密使用 libtorrent 内置实现，保持开启。
   - 源码缺失时构建仍可通过，应用以「下载内核未就绪」状态运行。
6. 应用层通过 `DownloadEngine` trait 访问内核，任务流转、去重、整理媒体库的逻辑与内核解耦，可单独测试。

## 验证

- 本机两个内核会话互传文件（做种 → 下载 → 进度 → 文件列表 → 内容一致）。
- 应用层全链路：选中的资源入队 → 以磁力派发 → 同步进度 → 完成后整理进媒体库。
- 断点数据：退出保存、重启恢复（含暂停状态与标签）、删除任务后清理。

## 风险与限制

- **Windows 构建**（MSVC）尚未实跑，需在 Windows 电脑上首次构建时确认（Linux 与 macOS 已通过）。
- **未启用 OpenSSL（已知限制）**：不支持 HTTPS tracker、HTTPS web seed、SSL 种子，HTTPS 代理也不会交给内核（BT 连接直连）。动漫资源普遍使用 HTTP/UDP tracker 与 DHT，影响很小。需要时引入 OpenSSL（Windows 需静态库或随包分发 DLL），并定义 `TORRENT_USE_OPENSSL`、`TORRENT_SSL_PEERS`。
- C++ 异常不能跨 FFI 传播：cxx 在边界捕获并转为 Rust 错误。
- 内核运行在应用进程内，内核崩溃会导致应用崩溃。

## 影响

- 删除 qBittorrent 进程托管与 WebUI 客户端代码。
- 安装包不再包含 qBittorrent，THIRD_PARTY_NOTICES 改为 libtorrent、try_signal（BSD-3-Clause）与 Boost（BSL-1.0）。
