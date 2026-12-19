# 开发指南

Android 独立版的环境、签名和回归步骤见 [Android 开发指南](android.md)。

## 环境

- [Node.js](https://nodejs.org/) 20.19 及以上的 20.x 或 22.12+、[Rust](https://rustup.rs/) 1.94+
- [Tauri 2 前置依赖](https://v2.tauri.app/start/prerequisites/)（Windows 另见 [Windows 构建](build-windows.md#1-一次性准备)）
- 调试桌面本地播放器接管时需要 mpv（macOS：`brew install --cask mpv`）

## 启动

```bash
npm install
bash scripts/fetch-deps.sh   # 获取下载内核源码（libtorrent + Boost 头文件，固定版本并校验）
npm run tauri dev
```

没有获取内核源码时也能构建运行，下载功能会显示「下载内核未就绪」。

## 常用命令

| 命令 | 说明 |
| --- | --- |
| `npm run tauri dev` | 启动桌面应用（开发模式，前端热更新，改 Rust 自动重编译） |
| `npm run dev` | 只在浏览器中预览界面（模拟数据，不需要 Rust） |
| `npm run typecheck` | TypeScript 类型检查 |
| `cargo test --manifest-path src-tauri/Cargo.toml` | Rust 测试 |
| `npm run build:android` | ARM64 APK 构建与验签，先配置 [SDK、NDK 与密钥](android.md) |
| `npm run build:win` | Windows 一键打包（见 [Windows 构建](build-windows.md#2-一键打包)） |
| `npm run licenses` | 生成第三方许可证清单 `THIRD_PARTY_LICENSES.txt`（打包时自动执行） |

每次功能迭代按 [项目规则](../../AGENTS.md) 核对 Android 影响。涉及共享页面、命令或播放逻辑时，在本次改动中完成 Android 适配，并按 [Android 回归清单](android.md#回归清单) 验证。

## 提交前自测

在仓库根目录运行以下命令。项目不运行 CI。

```bash
npm run typecheck
(cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test)
```

## 环境变量

| 环境变量 | 作用 |
| --- | --- |
| `ANINEST_DATA_DIR` | 应用数据目录；开发时可指向临时目录，避免和已安装的正式版共用数据 |
| `ANINEST_MPV_BIN` | 指定 mpv 可执行文件 |
| `ANINEST_THIRD_PARTY` | 构建时指定内核源码目录（默认 `third-party/`） |
| `ANINEST_ALLOW_NO_ENGINE` | 设为 `1` 时允许发布构建不含下载内核（仅用于调试） |
| `RUST_LOG` | 终端输出的日志级别，例如 `info` |
| `ANINEST_CLOUD_URL` | AniNest 云服务地址（[ADR 0012](adr/0012-cloud-service.md)）；设为空字符串关闭云服务，构建时设置会编入程序 |

服务端版的环境变量（`ANINEST_BIND`、`ANINEST_AUTH`、`ANINEST_MEDIA_DIR` 等）见 [NAS / Docker 部署](../guide/deploy.md#不用-docker-直接运行)。

## 目录速览

| 路径 | 内容 |
| --- | --- |
| `src/` | 前端（React + TypeScript），按功能分在 `src/features/` |
| `src/i18n/locales/` | 界面文案（`zh-CN.json`、`en-US.json`） |
| `src-tauri/src/` | 后端（Rust）：`providers/` 数据源与资源站，`subscription/` 追番与选种，`downloader/` 下载内核，`library/` 整理入库，`player/` 播放，`notify/` 通知，`server.rs` 服务端版 |
| `src/features/online/` | 选源、在线播放和 Android 媒体桥接 |
| `src-tauri/src/online/` | 测速、分片流、缓存与租约 |
| `src-tauri/src/android.rs`、`src-tauri/gen/android/` | Android 宿主、命令白名单与原生工程 |
| `deploy/` | Docker Compose 部署文件 |
| `scripts/` | 依赖获取、打包、发版脚本 |

## 更多

- [本机构建与发版](release.md)
- [Windows 构建](build-windows.md)
- [开发路线](roadmap.md)
- [架构决策记录](adr/)
- [UI 规范](design/ui-spec.md)
- [播放插帧](design/video-interpolation.md)
