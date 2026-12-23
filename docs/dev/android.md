# Android 独立版

> 安装、选集及计费网络设置见 [Android 用户指南](../guide/android.md)。本文面向开发者，涵盖宿主、构建、签名和回归。

面向 ARM64 手机，最低 Android 8.0（API 26）。请保持系统 WebView 更新。安装后可直接浏览季度和时间表、搜索、追番。应用不预置资源站。播放前在首次引导或设置中添加自己有权使用的资源站或 RSS 链接，再从番剧详情选集、选源。

## 工作方式

- Tauri 2 打包同一份 Vite 前端。发现、详情、追番、选源、进度和播放器控件沿用手机网页组件。平台判断集中在 `src/services/runtime.ts`，Android 不提供远端连接、下载任务和本地媒体库模式。
- `src-tauri/src/android.rs` 创建本机 Host，使用应用私有目录保存设置和数据库。常规命令通过白名单转给共享 `commands::dispatch`。新增业务优先修改共享命令与页面，新增命令还要核对 Android 白名单。修改网页后需重新构建 APK 才能更新手机上的页面。
- 在线管理器和 libtorrent 在手机内按需获取并校验分片。Media3 用带令牌的本机地址读取 Range 数据。媒体接口只监听 127.0.0.1 随机端口，无需配置电脑、NAS 或公网业务服务。获取元数据、资源和分片仍需联网，BT 可能产生上传流量。
- `src/features/online/android-media.ts` 将共享播放器的事件和操作映射至 Kotlin PlaybackPlugin。原生视频层位于透明 WebView 下方。Media3 负责解封装、视频解码调度和字幕，FFmpeg 扩展仅补充音频解码。MKV 能否播放取决于具体编码和设备能力，无服务端转码兜底。复杂 ASS 排版、字体和高位深视频需在目标设备验证。
- 仅前台播放。离开时暂停、保存进度，停止时释放播放器和在线会话，回到详情可继续播放。计费网络下默认限制在线播放和探测。受限命令列在 `activity.rs`：开流、测速和弹幕在离开应用、断网或计费网络未获允许时返回 `cancelled`；登录、注册、获取验证码、改密码和退出只受前台和网络限制，计费网络下可用。缓存默认 4 GiB，可在设置调整或清理空闲缓存。卸载或清除应用数据会移除本机追番记录。

## 构建与签名

从仓库根目录运行。已验证 macOS、JDK 21、Android SDK Platform 36、Build Tools 36.0.0、NDK 28.2.13676358。另需开发指南中的 Node、Rust，以及 make、openssl、curl、tar、shasum。以下目录按本机安装位置调整。

```bash
export JAVA_HOME="$HOME/Library/Android/jdk/Contents/Home"
export ANDROID_HOME="$HOME/Library/Android/sdk"
export NDK_HOME="$ANDROID_HOME/ndk/28.2.13676358"
rustup target add aarch64-linux-android
npm ci
bash scripts/fetch-deps.sh
npm run build:android
```

Android 工程在 `src-tauri/gen/android`，包含手写插件，请勿重新初始化。首次构建自动获取、校验 Media3 和 FFmpeg 源码并编译音频库。升级 Media3 时同步更新 Gradle 依赖、源码目录和 `scripts/android-audio.sh` 的版本与校验值。

签名产物在 `src-tauri/target/AniNest-<版本>-android-arm64.apk`。脚本使用 apksigner 验签、检查 16 KB 对齐并打印 SHA-256。首次运行自动创建 `~/.android/aninest/`，请加密备份其中的 `aninest.p12` 和 `password`，勿提交或随包分发。换构建机时将这两个文件恢复到同一目录，或指定 ANINEST_ANDROID_SIGNING_DIR。覆盖升级需保持包名和签名一致，发布新版时同步递增 Cargo 和 npm 版本。应用启动约 15 秒后在前台自动检查 GitHub Release，此后每 6 小时检查一次，发现新版本就弹出更新窗口。用户确认后，应用在前台下载 APK，按 Release 资源的大小和 SHA-256 校验，再打开系统安装界面覆盖安装。离开前台会中断下载，计费网络需先允许使用移动数据。首次更新需允许 AniNest 安装未知应用。只有正式 Release 附带 `AniNest-<版本>-android-arm64.apk` 时才会提示更新。构建不会自动上传，发版时需手动上传 APK。

## 回归清单

每次迭代从变更入口走到实际操作，按影响范围选择以下检查。关注手机端独有的底部菜单、空态、弹窗和返回键。涉及共享命令时同时核对 Android 白名单与后端的模式限制。例如订阅资源列表在在线模式下不应显示「改用此版本」和「确认集号」，资源库模式保留这些操作。

从仓库根目录构建后，在已连接的专用测试设备上覆盖安装并启动。连接多台设备时用 `adb -s <序列号>` 指定目标。使用相同签名，避免清除已有数据。

```bash
npm run build:android
apk="src-tauri/target/AniNest-$(node -p 'require("./package.json").version')-android-arm64.apk"
"$ANDROID_HOME/platform-tools/adb" install -r "$apk"
"$ANDROID_HOME/platform-tools/adb" shell am start -W -n com.aninest.android/.MainActivity
```

1. 在 4 KB 和 16 KB 页 ARM64 设备上安装，检查引导、网络检测、季番、追番、重启后的本地记录。未配置资源时应提示添加资源站。
2. 使用有授权的源，覆盖从添加 RSS、匹配剧集、选源、缓冲到播放。测试 MP4 和多音轨 MKV、字幕、拖动和横竖屏切换，检查后台停播与重启续播。
3. 切换 Wi-Fi 和计费网络，核对确认、探测开关和空闲缓存清理。使用相同密钥覆盖安装并检查进度。
4. 涉及播放页或弹幕时，播放带弹幕的剧集，检查弹幕平滑移动（不随原生快照 300 ms 一跳）、暂停冻结、拖动后重排，锁定竖屏全屏后与画面一起旋转，以及「更多 → 弹幕设置」的开关和选项。竖屏和锁竖屏全屏下分别点发弹幕入口，输入条应贴在键盘上方，视频位置不跳。接入云服务的构建要先登录 AniNest 账号才有远端弹幕，未登录时弹幕设置里应有登录提示。没有接入的构建只有本地弹幕，可在 WebView 调试中调用 `send_danmaku` 写入测试数据。
5. 运行网页播放器回归、桌面和服务端 Rust 测试，确保共享改动兼容其他平台。

全屏回归时先锁定竖屏，分别用 APK 和触屏浏览器播放横版视频。网页端可在测试页控制台执行 `screen.orientation.lock = () => Promise.reject(new Error("locked"))` 模拟锁定横屏失败，再点全屏。检查画面、字幕、控件和进度拖动方向一致，切到系统横屏后不会再旋转一次，退出后恢复原布局。APK 还需检查不支持 `100dvh` 的旧版 WebView，确认竖屏进入全屏后仍有画面。

在 Android 模拟器的开发者选项中启用高刘海，确保状态栏与导航栏高度不同。播放四周有明显边框的 16:9 测试片，分别在锁定竖屏后点全屏、系统横屏和反向横屏时收起工具栏，用 `adb exec-out screencap -p > fullscreen.png` 截图。按观看方向从屏幕边缘量到视频边框，计入系统栏，两侧黑边应等宽（奇数像素差允许相差 1 px）。退出后检查普通页面恢复原安全边距，测试结束恢复模拟器设置。

### 本地复现在线播放

在专用测试设备上用自制短片运行以下命令，第二个参数替换成发现页中已开播的番剧全名。测试脚本会读取整个短片到内存，用该名称生成第 1 集的 RSS 条目、私有种子和 WebSeed。此脚本只用于模拟外部内容源，APK 本身无需安装 Python 或连接电脑。

```bash
adb reverse tcp:18846 tcp:18846
python3 tests/playback/android_feed.py /path/to/test.mkv '番剧全名'
```

添加资源站时填写 `http://127.0.0.1:18846/rss/search/test`，打开对应番剧的第 1 集，选择 Fixture。终端应显示 RSS、种子和分片请求。结束后移除测试站点，停止脚本并运行 `adb reverse --remove tcp:18846`。
