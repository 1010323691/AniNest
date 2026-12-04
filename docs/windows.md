# Windows 部署

本文覆盖 Windows 上的全部用法：从源码构建安装包、安装与首次配置、播放器、数据与日志、升级卸载，以及开发调试和常见问题。流程于 2026-12-04 在 Windows 11 x64 上完整走过一遍（构建、安装、播放、卸载）。

Windows 上有两种跑法：

| 形态 | 适合 | 说明 |
|---|---|---|
| **桌面版**（本文主体） | 自己用的电脑 | 应用窗口 + 托盘，mpv 独立窗口播放 |
| 服务端版 | 常开的 Windows 主机，想用手机/电视的浏览器访问 | 用 Docker Desktop 或直接运行 `aninest-server`，见 [部署方式](deploy.md) |

项目暂不提供预编译安装包，桌面版需要先[从源码构建](#从源码构建安装包)。

---

## 系统要求

- Windows 10 1809 及以上，或 Windows 11，x64。
- WebView2 运行时：Windows 11 自带；Windows 10 上缺失时，安装包会联网下载安装（安装包内嵌的是引导程序，安装时需要联网）。
- 其他都不需要另装：不需要 VC++ 运行库（C/C++ 运行库已静态链接），不需要显卡 Vulkan 驱动（附带 mpv 时一并附带了 Vulkan 加载器），不需要下载软件或 .NET。

### 安装包里有什么

| 组件 | 怎么提供 | 说明 |
|---|---|---|
| AniNest 程序（含 libtorrent 下载内核、SQLite、TLS） | 静态链接进 `AniNest.exe` | 只依赖 Windows 10 起自带的系统库和 UCRT |
| 界面运行时 WebView2 | Windows 11 自带；缺失时安装包联网安装 | 唯一可能需要联网补装的组件 |
| 播放器 mpv（含 FFmpeg、libass） | 构建时用 `fetch-mpv.ps1` 放入 `mpv\` | 不附带时需要使用者自己装，见[播放器](#播放器mpv) |
| Vulkan 加载器 `vulkan-1.dll` | 随 mpv 放在 `mpv\` | mpv 的硬依赖；没有它，老款核显、虚拟机上 mpv 起不来 |
- 磁盘：安装后约 140 MB（其中 mpv 约 125 MB；不附带 mpv 时约 15 MB）；番剧文件按实际占用。

## 安装

1. 双击 `AniNest_<版本>_x64-setup.exe`。
2. 安装包**未签名**，SmartScreen 会提示「Windows 已保护你的电脑」：点「更多信息」→「仍要运行」。发布时请同时提供 SHA-256（一键打包会生成 `.sha256` 文件，见[一键打包](#2-一键打包)），使用者可以先核对：

   ```powershell
   Get-FileHash .\AniNest_0.1.0_x64-setup.exe -Algorithm SHA256
   ```

3. 安装模式是「仅当前用户」，**不需要管理员权限**，程序装在 `%LOCALAPPDATA%\AniNest\`，开始菜单会出现「AniNest」。
4. 首次启动下载内核会监听 BT 端口（默认 6881，被占用时自动换一个）。如果 Windows 防火墙弹窗，勾选「专用网络」并允许；拒绝也能下载，只是可连接的节点少一些、速度慢一些。

> 程序目录和数据目录是同一个文件夹 `%LOCALAPPDATA%\AniNest\`：程序文件（`AniNest.exe`、`mpv\`、`uninstall.exe` 等）在根目录，数据在 `config\`、`database\` 等子目录里。两者互不覆盖，卸载时只删程序文件，见[卸载](#卸载)。

## 首次配置

打开应用后按顺序做三件事：

1. **设置 → 存储位置**：确认保存位置。默认是 `%USERPROFILE%\Videos\AniNest`，其下 `Downloads`（下载中）和 `Anime`（整理好的番剧）。
   - 下载目录和媒体库放在**同一个分区**（同一个盘符）。整理入库用 NTFS 硬链接，不占双份空间、不影响做种；跨盘时会自动退化为复制，占双份空间。
   - 媒体库要给 Jellyfin / Emby / Plex 用时，把保存位置指向它们扫描的目录即可，命名规则见 README。
2. **设置 → 资源站**：粘贴资源站链接添加。程序不内置任何资源站，详见 README 的「资源站」一节。
3. **发现** 里找到想看的番，点「追番」。之后的检查、下载、整理自动完成。

需要代理时，在「设置 → 高级设置 → 网络」填写代理地址（支持 `http`、`https`、`socks5`，例如 `http://127.0.0.1:7890`；需要认证时写成 `http://用户名:密码@主机:端口`）。地址里的密码不会写进数据库，而是存在 Windows 凭据管理器里（「控制面板 → 凭据管理器 → Windows 凭据」中带 AniNest 字样的一项）。

中国大陆无法直连 Bangumi 番组计划（`api.bgm.tv`、`lain.bgm.tv`）。没有代理时，在同一处的「备用数据源」选一个第三方反代（bgm.lat 或 AniBT），或选「自定义」填写自建反代的接口与图片地址。程序始终先试官方，连不上才改用备用源，之后 30 分钟内直接走备用源；备用源只用来读取公开的番剧资料，不发送任何账号信息。

## 播放器（mpv）

桌面版用 mpv 独立窗口播放：硬件解码、断点续播、播完自动下一集、自动加载同名字幕（`.ass`、`.srt` 等）。字幕/音轨切换、倍速、全屏用 mpv 自带的控制条和快捷键。

应用按下面的顺序查找 mpv，找到第一个就用：

1. 环境变量 `ANINEST_MPV_BIN` 指定的文件；
2. 安装目录下的 `mpv\mpv.exe`（构建时随包附带的 mpv）；
3. `PATH` 里的 `mpv.exe`。

都找不到时，点播放会提示「未找到播放器组件」。安装包没有附带 mpv 时，自己装一个再告诉应用位置：

```powershell
winget install --id shinchiro.mpv
```

这个安装器**不会把 mpv 加进 PATH**（装在 `C:\Program Files\MPV Player\`），需要再设一个用户环境变量，然后完全退出 AniNest（托盘图标右键退出）再打开：

```powershell
[Environment]::SetEnvironmentVariable('ANINEST_MPV_BIN', 'C:\Program Files\MPV Player\mpv.exe', 'User')
```

应用给 mpv 使用独立的配置目录（`%LOCALAPPDATA%\AniNest\runtime\mpv`），不会读取或改动你自己的 mpv 配置。硬件解码默认开启（`auto-safe`），个别显卡花屏或黑屏时在「设置 → 高级设置 → 播放」关闭；同一处还能关闭断点续播和自动播放下一集。

## 托盘、开机启动与多开

- 点窗口的关闭按钮默认缩到托盘，后台继续检查和下载；要真正退出，右键托盘图标选「退出」。可在「设置 → 启动与后台」关闭「关闭窗口时保留在托盘」。
- 「开机自动启动」打开后，开机时直接进托盘、不弹主窗口（写入当前用户的启动项）。
- 同一时间只能运行一个 AniNest；再次打开会把已运行的窗口调到前台。

## 数据与日志

数据都在 `%LOCALAPPDATA%\AniNest\`：

| 子目录 | 内容 |
|---|---|
| `database\aninest.db` | 数据库：设置、追番、下载任务、媒体库与播放进度（SQLite，含 `-wal`、`-shm` 文件） |
| `cache\` | 番剧资料与封面缓存，可删除，删后自动重新获取 |
| `logs\` | 日志 `aninest.<日期>.log`，按天切分、保留最近 7 天 |
| `runtime\` | 运行时文件（mpv 配置目录等） |
| `config\`、`backups\` | 桌面版目前不使用（设置保存在数据库里） |

- 反馈问题时附上当天的日志；需要更详细的日志，在「设置 → 高级设置 → 诊断」调高日志级别。
- 备份或迁移到另一台电脑：完全退出应用后，复制整个 `%LOCALAPPDATA%\AniNest\database\` 和媒体目录即可。新电脑上媒体目录路径不同时，在设置里改保存位置后点「媒体库 → 重新扫描」。
- 设置环境变量 `ANINEST_DATA_DIR` 可以把数据放到别处（例如做成便携版）。

## 升级

直接运行新版本的安装包覆盖安装。数据库会在启动时自动迁移，设置、追番、进度都保留。安装前先完全退出正在运行的 AniNest。

## 卸载

「设置 → 应用 → 已安装的应用」里卸载 AniNest，或运行 `%LOCALAPPDATA%\AniNest\uninstall.exe`。

- 卸载只删除程序文件（含 `mpv\`）、开始菜单快捷方式和卸载记录，**数据目录和媒体文件都保留**，重新安装后一切照旧。卸载向导里「删除应用程序数据」的勾选项清理的是界面缓存目录 `%LOCALAPPDATA%\com.aninest.desktop\`（WebView 数据），不会删除番剧数据。
- 要彻底清除：卸载后手动删除 `%LOCALAPPDATA%\AniNest\` 和 `%LOCALAPPDATA%\com.aninest.desktop\`；番剧文件在你设置的保存位置，按需删除。
- 开机启动项和凭据管理器里的代理密码：卸载前先在设置里关闭开机启动、清空代理密码，或事后在「任务管理器 → 启动应用」和凭据管理器里手动删除。

---

## 从源码构建安装包

在 Windows 本机构建（不建议在 Mac 上交叉编译，原因见 [本机构建与发版](release.md)）。环境装好之后，以后每次迭代只需要一条命令：`npm run build:win`。

### 1. 一次性准备

在 PowerShell 中用 winget 安装（安装 VS 生成工具会弹出管理员权限确认，耗时 10–20 分钟）：

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --norestart --nocache --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

```powershell
winget install --id Rustlang.Rustup
```

```powershell
winget install --id OpenJS.NodeJS.LTS
```

```powershell
winget install --id Git.Git
```

```powershell
winget install --id 7zip.7zip
```

| 组件 | 要求 | 用途 |
|---|---|---|
| VS 2022 生成工具 | 「使用 C++ 的桌面开发」工作负载（含 MSVC 与 Windows 11 SDK） | 编译 libtorrent 与 Rust 的 MSVC 链接；`dumpbin` 用于产物检查 |
| Rust | 1.85+，默认 `stable-x86_64-pc-windows-msvc` 工具链 | 后端 |
| Node.js | 20+（推荐 22 LTS） | 前端构建与 Tauri CLI |
| Git for Windows | 附带的 Git Bash 用来运行 `scripts/fetch-deps.sh` | 获取源码与内核依赖 |
| 7-Zip | 附带 mpv 时需要（默认附带） | 解压 mpv；检查安装包内容 |

装完后**关掉所有终端再重新打开**，让新的 PATH 生效。然后获取源码：

```powershell
git clone <仓库地址> AniNest
```

### 2. 一键打包

在仓库目录的 PowerShell 中：

```powershell
npm run build:win
```

脚本 `scripts/build-windows.ps1` 依次完成下面几步，每一步都可以重复执行，已经就绪的部分会自动跳过，任何一步失败都会中止并说明原因：

| 步骤 | 内容 | 什么时候跳过 |
|---|---|---|
| 检查环境 | Rust、Node.js、Git Bash、MSVC、7-Zip 是否齐全；刚装完 Rust 还没重开终端时自动补上 PATH | — |
| 前端依赖 | `npm ci` | `package-lock.json` 没变 |
| 下载内核源码 | `scripts/fetch-deps.sh`：libtorrent（固定提交）与 Boost 头文件（固定 SHA-256） | 已存在且校验通过 |
| 随包 mpv | `scripts/fetch-mpv.ps1`：按 `scripts/mpv-windows.json` 固定的版本下载、校验，附带 Vulkan 加载器与许可证全文 | 已是同一版本 |
| 自测 | `npm run typecheck`、`cargo fmt --check`、`cargo clippy -D warnings`、`cargo test` | 加 `-SkipChecks` |
| 构建 | `tauri build --bundles nsis`，带上 release 配置（生成第三方许可证清单）和 mpv 配置 | — |
| 检查产物 | `AniNest.exe` 不依赖 VC++ 运行库；安装包里的程序、许可证、`mpv\mpv.exe`、`mpv\vulkan-1.dll` 等文件齐全；生成 `.sha256` 文件 | — |

可选参数（写在 `--` 后面）：

```powershell
npm run build:win -- -SkipChecks
```

```powershell
npm run build:win -- -NoMpv
```

- `-SkipChecks`：跳过自测，只打包。适合刚跑过测试、只想重新出包的时候。
- `-NoMpv`：不附带 mpv，安装包从约 42 MB 降到约 7 MB，使用者需要按[播放器](#播放器mpv)一节自己安装 mpv。

产物在 `src-tauri\target\release\bundle\nsis\`：

- `AniNest_<版本>_x64-setup.exe`：安装包，附带 mpv 时约 42 MB；
- `AniNest_<版本>_x64-setup.exe.sha256`：校验值，发布时一起提供。

版本号取自 `src-tauri/Cargo.toml` 的 `version`（`tauri.conf.json` 不写版本，Tauri 自动取 Cargo.toml 的），发新版前改这里即可，`package.json` 可一并改。

耗时参考：首次构建要编译 libtorrent 并做 LTO，一台近年的笔记本上约 4.5 分钟，加上自测约 8 分钟；只改了应用代码时重新打包约 3 分钟。配置较低的电脑可能要 15 分钟以上。首次打包时 Tauri 还会下载 NSIS 及其插件和 WebView2 引导程序（来自 GitHub 与微软），需要能访问外网。杀毒软件实时扫描 `src-tauri\target\` 会明显拖慢构建，可以把该目录加入排除项。

### 3. 升级随包的 mpv

随包 mpv 的版本固定在 `scripts/mpv-windows.json`，升级只改这个文件的三项，下次 `npm run build:win` 会自动重新下载：

1. `url`：在 shinchiro/mpv-winbuild-cmake 的 GitHub Releases 里选一个版本，取名为 `mpv-x86_64-<日期>-git-<提交>.7z` 的文件地址（不带 `-v3` 的通用版本，兼容所有 x64 处理器）。
2. `sha256`：Releases 页面上该文件显示的 SHA-256；也可以下载后用 `Get-FileHash` 自己算。
3. `ref`：文件名里 `git-<提交>` 是 mpv 的短提交号，这里要填完整的 40 位提交（脚本用它下载与二进制对应的许可证文本）。在 mpv-player/mpv 仓库里打开该提交可以看到；装了 GitHub CLI 时也可以：

   ```powershell
   gh api repos/mpv-player/mpv/commits/<短提交号> --jq .sha
   ```

Vulkan 加载器的版本和校验值固定在 `scripts/fetch-mpv.ps1` 开头，一般不需要动。换版本时在 LunarG 的 Vulkan SDK 下载页找 Windows 的「Runtime Components」压缩包。

### 4. 分步打包（排查问题时用）

一键脚本出错时，可以按下面的步骤手动执行，定位是哪一步出的问题。在 Git Bash 中：

```bash
npm ci
bash scripts/fetch-deps.sh
powershell -ExecutionPolicy Bypass -File scripts/fetch-mpv.ps1
npx tauri build --bundles nsis --config src-tauri/tauri.release.conf.json --config src-tauri/tauri.mpv.conf.json
```

- `fetch-mpv.ps1` 不带参数时使用 `scripts/mpv-windows.json` 的版本，每次都会清空重下；加 `-IfChanged` 则版本没变时跳过。
- 不附带 mpv 时，构建命令去掉第二个 `--config`。
- `tauri.release.conf.json` 必须带上：它会先生成 `THIRD_PARTY_LICENSES.txt`，再把它和 `LICENSE` 一起放进安装包。
- 检查是否依赖 VC++ 运行库：在「Developer PowerShell for VS 2022」里运行 `dumpbin /dependents src-tauri\target\release\AniNest.exe`，输出里不应有 `MSVCP`、`VCRUNTIME`。仓库根目录的 `.cargo/config.toml` 开启了静态链接；新加的 C/C++ 依赖如果绕过 `cc` 自行编译，可能会把它们重新带进来，一键脚本会检查到并报错。

### 5. 发布前实机检查

一键脚本自动检查不到运行时的表现，发布前实装一次安装包，至少确认：

- [ ] 启动后「时间表」「发现」能加载番剧资料与封面；
- [ ] 日志里有「下载内核已启动」，「下载」页没有显示「下载内核未就绪」；
- [ ] 放一个视频进媒体库、点「重新扫描」后能播放，字幕自动加载，播完自动下一集，中途关闭后再次打开从断点继续；
- [ ] 任务栏和托盘图标清晰；
- [ ] 覆盖安装旧版本后数据仍在。

---

## 开发调试

```bash
npm run tauri dev
```

启动开发版（前端热更新，改 Rust 代码会自动重新编译并重启）。开发版没有随包 mpv，用环境变量指定：

```bash
ANINEST_MPV_BIN="C:\\Program Files\\MPV Player\\mpv.exe" npm run tauri dev
```

| 环境变量 | 作用 |
|---|---|
| `ANINEST_MPV_BIN` | 指定 mpv 可执行文件 |
| `ANINEST_DATA_DIR` | 应用数据目录（默认 `%LOCALAPPDATA%\AniNest`）；开发时可指向临时目录，避免和已安装的正式版共用数据 |
| `ANINEST_THIRD_PARTY` | 内核源码目录（默认 `third-party\`） |
| `ANINEST_ALLOW_NO_ENGINE` | 设为 `1` 时允许发布构建不含下载内核（仅用于调试） |
| `RUST_LOG` | 终端输出的日志级别，例如 `info` |

只调界面时，`npm run dev` 在浏览器里用模拟数据预览，不需要 Rust。

### 更换应用图标与安装程序图片

Windows 用到的图标和安装向导图片都由 `scripts/gen-windows-icons.py` 从源图生成，结果入库，构建时不重新生成。换了源图或想改设计时，改完运行一次（需要 Pillow：`pip install pillow`）：

```powershell
python scripts/gen-windows-icons.py
```

| 产物 | 源图 | 用在哪里 |
|---|---|---|
| `src-tauri/icons/icon.ico` | `src-tauri/icons/icon.png` | 嵌入 `AniNest.exe`：任务栏、Alt+Tab、托盘按当前缩放比例取对应尺寸；同时是安装程序 exe 的图标 |
| `src-tauri/icons/installer/sidebar.bmp` | `src/assets/illustrations/goodbye.webp` | 安装向导欢迎页、完成页左侧竖图 |
| `src-tauri/icons/installer/header.bmp` | `src-tauri/icons/icon.png` | 安装向导其他页面顶部横幅 |

- ICO 包含 16 到 256 共 15 个尺寸，覆盖 100%–250% 缩放，最大的放在第一项（Tauri 只用第一项生成其他平台的窗口图标）。缺少某个尺寸时系统会拿相近尺寸缩放，图标发虚。
- 安装向导图片按推荐尺寸（164×314、150×57）的 2 倍生成，NSIS 会缩放到控件的实际像素大小，高分屏上也清晰。BMP 不支持透明，背景直接画进图里。
- 三者在 `src-tauri/tauri.conf.json` 的 `bundle.windows.nsis` 里配置（`installerIcon`、`sidebarImage`、`headerImage`）。

## 常见问题

**装完 Rust / Node 后提示 `rustc`、`cargo`、`node` 找不到**
关掉所有终端（包括编辑器里的终端）重新打开。仍不行时检查 `%USERPROFILE%\.cargo\bin` 是否在用户 PATH 里。

**编译报 `link.exe not found`、`cl.exe` 找不到，或找不到 `windows.h`**
VS 生成工具没装「使用 C++ 的桌面开发」工作负载。打开「Visual Studio Installer」→ 修改「生成工具 2022」→ 勾选该工作负载（含 MSVC 和 Windows SDK）。

**构建时报「发布构建缺少下载内核源码」**
`third-party/` 不完整。用 `npm run build:win` 打包会自动获取；手动构建时在 Git Bash 里运行 `bash scripts/fetch-deps.sh`。

**`fetch-deps.sh` 下载失败**
它要访问 GitHub 和 archives.boost.io；随包 mpv 还要访问 GitHub 与 sdk.lunarg.com。网络不通时先设置代理再打包，例如在 PowerShell 中执行 `$env:HTTPS_PROXY = "http://127.0.0.1:7890"` 后运行 `npm run build:win`（Git Bash 里的下载也会使用这个代理）。

**点播放提示「未找到播放器组件」**
安装包没附带 mpv，且 `ANINEST_MPV_BIN` 和 PATH 里都没有。按[播放器](#播放器mpv)一节安装并设置环境变量，然后**从托盘彻底退出**再打开（只关窗口不会重新读取环境变量）。

**播放黑屏、花屏或卡顿**
在「设置 → 高级设置」关闭硬件解码后重试。

**「下载」页显示「下载内核未就绪」**
这是开发构建时没有获取内核源码的结果。在 Git Bash 里运行 `bash scripts/fetch-deps.sh` 后重新构建。

**整理入库后磁盘占用翻倍**
下载目录和媒体库不在同一个分区，硬链接不可用，已改为复制。把两者放到同一个盘符下。

**番剧资料加载不出来**
需要能访问 Bangumi 番组计划。网络受限时在「设置 → 高级设置 → 网络」配置代理，或选一个「备用数据源」。
