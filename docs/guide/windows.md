# Windows 桌面版

**简体中文** · [English](windows.en.md)

本文介绍 Windows 桌面版的安装、播放器、托盘、升级与卸载。想自己从源码构建安装包，见 [Windows 构建](../dev/build-windows.md)。

Windows 上有两种跑法：

| 形态 | 适合 | 说明 |
|---|---|---|
| **桌面版**（本文） | 自己用的电脑 | 应用窗口 + 托盘，应用内播放（开超分 / 插帧时用 mpv 窗口） |
| 服务端版 | 常开的 Windows 主机，想用手机 / 电视的浏览器访问 | 用 Docker Desktop 或直接运行 `aninest-server`，见 [NAS / Docker 部署](deploy.md) |

## 系统要求

- Windows 10 1809 及以上，或 Windows 11，x64。
- WebView2 运行时：Windows 11 自带；Windows 10 上缺失时，安装包会联网下载安装。
- 其他都不需要另装：C/C++ 运行库已静态链接，安装包自带 mpv 播放器、Vulkan 加载器和 ffmpeg，不需要下载软件或 .NET。
- 磁盘：安装后约 310 MB（其中 mpv 约 125 MB，播放页抽取字幕用的 ffmpeg 约 170 MB）；番剧文件按实际占用。

## 安装

1. 从 [Releases](https://github.com/1010323691/AniNest/releases) 下载 `AniNest_<版本>_x64-setup.exe`，双击运行。
2. 安装包**未签名**，SmartScreen 会提示「Windows 已保护你的电脑」：点「更多信息」→「仍要运行」。可以先用同一页的 `.sha256` 文件核对：

   ```powershell
   Get-FileHash .\AniNest_<版本>_x64-setup.exe -Algorithm SHA256
   ```

3. 安装模式是「仅当前用户」，**不需要管理员权限**，程序装在 `%LOCALAPPDATA%\AniNest\`，开始菜单会出现「AniNest」。
4. 下载内核会监听 BT 端口（默认 6881，可在「设置 → 高级设置 → 下载」修改）。Windows 防火墙弹窗时勾选「专用网络」并允许；拒绝也能下载，只是可连接的节点少一些。

> 程序目录和数据目录是同一个文件夹 `%LOCALAPPDATA%\AniNest\`：程序文件（`AniNest.exe`、`mpv\`、`uninstall.exe` 等）在根目录，数据在 `database\`、`logs\` 等子目录里，互不覆盖。

首次启动会进入三步引导（存放位置 → 资源站 → 网络检测），见 [快速上手](getting-started.md#首次启动引导)。

## 播放器（mpv）

桌面版默认在应用内的播放页播放，MKV 内封字幕用随安装包分发的 ffmpeg 抽取。以下情况改用 mpv 独立窗口：开了「超分」或「插帧」；播放页解码不了的编码（常见于没装 HEVC 扩展的电脑），会保存进度后自动转到 mpv 接着播。

mpv 窗口里：硬件解码、断点续播、自动下一集、自动跳过片头片尾（有社区数据时）、自动加载同名字幕；每部番记住上次选的字幕和音轨。字幕 / 音轨切换、倍速、全屏用 mpv 自带的控制条和快捷键；按 `s` 截图（保存到「图片\AniNest」），按 `>` / `<` 切换下一集 / 上一集。

应用按下面的顺序查找 mpv，用找到的第一个：

1. 环境变量 `ANINEST_MPV_BIN` 指定的文件；
2. 安装目录下的 `mpv\mpv.exe`（安装包自带）；
3. `PATH` 里的 `mpv.exe`。

都找不到时，点播放会提示未找到播放器。可以自己装一个，再用环境变量告诉应用位置，然后从托盘彻底退出 AniNest 再打开：

```powershell
winget install --id shinchiro.mpv
```

```powershell
[Environment]::SetEnvironmentVariable('ANINEST_MPV_BIN', 'C:\Program Files\MPV Player\mpv.exe', 'User')
```

应用给 mpv 使用独立的配置目录（`%LOCALAPPDATA%\AniNest\runtime\mpv`），不会读取或改动你自己的 mpv 配置。硬件解码默认开启，个别显卡花屏或黑屏时在「设置 → 高级设置 → 播放」关闭；同一处还能关闭断点续播、自动下一集和自动跳过片头片尾。

## 托盘、开机启动与多开

- 点窗口的关闭按钮默认缩到托盘，后台继续检查和下载；要真正退出，右键托盘图标选「退出」。可在「设置 → 通用」关闭「关闭窗口时保留在托盘」。
- 「开机自动启动」打开后，开机时直接进托盘、不弹主窗口。
- 同一时间只能运行一个 AniNest；再次打开会把已运行的窗口调到前台。

## 数据与日志

数据都在 `%LOCALAPPDATA%\AniNest\`，各子目录的含义、备份与迁移见 [数据与备份](data.md)。代理密码和推送渠道的凭据存在 Windows 凭据管理器里（「控制面板 → 凭据管理器 → Windows 凭据」中带 AniNest 字样的项）。

## 升级

应用启动后和之后每 6 小时检查一次新版本，发现后弹窗展示更新内容，点「立即更新」即自动下载、校验签名、安装并重启，设置、追番、进度都保留。也可以点左侧导航栏底部的「检查更新」手动检查（发现新版本时这里会变成粉色的「有新版本」），或直接运行新版本的安装包覆盖安装（先从托盘完全退出）。

## 卸载

「设置 → 应用 → 已安装的应用」里卸载 AniNest，或运行 `%LOCALAPPDATA%\AniNest\uninstall.exe`。

- 卸载只删除程序文件（含 `mpv\`）、开始菜单快捷方式和卸载记录，**数据目录和媒体文件都保留**，重新安装后一切照旧。卸载向导里「删除应用程序数据」清理的是界面缓存目录 `%LOCALAPPDATA%\com.aninest.desktop\`（WebView 数据），不会删除番剧数据。
- 要彻底清除：卸载后手动删除 `%LOCALAPPDATA%\AniNest\` 和 `%LOCALAPPDATA%\com.aninest.desktop\`；番剧文件在你设置的保存位置，按需删除。
- 开机启动项和凭据管理器里的密码：卸载前先在设置里关闭开机启动、清空代理与推送渠道，或事后在「任务管理器 → 启动应用」和凭据管理器里手动删除。

常见问题见 [FAQ](faq.md)。
