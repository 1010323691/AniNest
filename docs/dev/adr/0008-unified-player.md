# ADR 0008：三端统一用播放页，桌面版按条件改用 mpv

- 状态：已接受（2026-12-06），部分取代 [ADR 0004](0004-player.md)

## 背景

播放页（`src/features/library/web-player*.tsx`：选集、跳过片头片尾、ASS 字幕、宽屏 / 网页全屏 / 小窗）原先只有网页版在用，桌面版一律弹出 mpv 独立窗口（ADR 0004），同一套界面在 Windows 和 macOS 上用不到。

桌面版的 WebView 本身就能播放视频，和网页版缺的只是两样东西：读取媒体文件的 HTTP 接口，以及抽取 MKV 内封字幕用的 ffmpeg。Docker 镜像靠 axum 的 `/api/media/*` 和 apt 安装的 ffmpeg 提供这两样，桌面版照搬即可。

## 决策

三端默认都用播放页。桌面版只在以下情况改用 mpv 独立窗口（判断在 `src/features/library/player-route.ts`）：

| 情况 | Windows | macOS | 原因 |
|---|---|---|---|
| 开了超分或插帧 | mpv | mpv | FSR 着色器和 RIFE 插帧都只能在 mpv 里运行，`<video>` 拿不到解码后、渲染前的帧 |
| MKV 等非 MP4 / MOV 封装 | 播放页 | mpv | WKWebView（Safari 内核）不支持 MKV；WebView2（Chromium）能播 H.264 MKV |
| 播放页报解码失败或编码不支持 | mpv（自动转） | mpv（自动转） | 如没装 HEVC 扩展的 Windows；先保存进度，mpv 从同一位置接着播 |

实现：

- 媒体与字幕路由抽到 `src-tauri/src/media_http.rs`，服务端版挂在网页服务上（照旧经过访问控制），桌面版另起只监听 `127.0.0.1` 随机端口的媒体服务。路径前缀是每次启动随机生成的令牌，前端通过 `get_media_base` 命令取得地址。
- Windows 安装包随包分发 ffmpeg / ffprobe（`scripts/fetch-ffmpeg.ps1`，LGPL 共享库构建），用来抽取内封字幕和字体附件。macOS 上的 MKV 都交给 mpv，所以不带 ffmpeg；装了 Homebrew 的 ffmpeg 时也会用上。
- 播放页打开前先关掉 mpv，免得两边同时播放。播放页顶栏在桌面版可以拖动窗口，右侧放窗口按钮。

ADR 0004 里关于 mpv 会话的部分（JSON IPC、独立配置目录、进度保存、连播）不变，仍用于上表中走 mpv 的情况。

## 后果

- Windows 安装包变大，多出 ffmpeg 共享库。
- 播放页没有硬件解码开关：由 WebView 自行决定。「高级设置 → 播放」里的硬件解码只对 mpv 生效。
- 字幕选择各自记忆：播放页记在 localStorage，mpv 记在自己的配置目录。

## 待验证

- macOS：WKWebView 从 `tauri://localhost` 加载 `http://127.0.0.1` 的视频和字幕（WebKit 把回环地址视为安全来源）。如果被拦，改用 Tauri 自定义协议并自行实现 Range 分块。
- Windows：WebView2 页面（`http://tauri.localhost`）访问回环地址是否触发 Private Network Access 限制；只有音频编码不支持（如 FLAC、AC3）时 `<video>` 会不会报错。
