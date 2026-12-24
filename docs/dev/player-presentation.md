# 播放器全屏、居中与状态栏

## 先区分播放宿主和媒体来源

[显示策略](../../src/features/library/player-presentation.ts)负责选择布局，[WebPlayer](../../src/features/library/web-player.tsx)负责应用和撤销。修改某一端时，同时验证表中与它共享入口的另一端。

| 入口 | 谁负责全屏和居中 | 必须隔离的行为 | 弹幕 |
|---|---|---|---|
| Android 独立版，仅在线 | WebPlayer 通知 android-media，MainActivity 对称处理系统栏和刘海，PlaybackPlugin 对齐 Media3 和 WebView | 即使 WebView 声明支持全屏，也不能单独放大 DOM。禁用网页像素修正和网页黑底，保持原生视频层透明通道 | 舞台内弹幕层，时钟在原生快照之间插值 |
| Android 手机、平板网页及主屏幕网页 | 触屏优先让占位元素进入 DOM 全屏。仅此时按设备像素比估计偶数像素边界，限未缩放且差 1–2 px | 不调用 Android 插件，不套用 iOS 状态栏高度，不写死 1 px 平移。奇数屏和厂商浏览器须看截图 | 舞台内弹幕层 |
| iPhone、iPad 主屏幕网页 | 网页全屏时按屏幕方向计算视口外状态栏，宽度误差 ≤1 CSS px 且高度差在 (0, 80] CSS px 才补偿 | 竖屏锁定时补在旋转后的右侧，横屏补在底部。分屏宽度不符或已进入 DOM 全屏时跳过 | 舞台内弹幕层，随旋转舞台变换 |
| Safari 普通标签页、其他触屏浏览器 | 优先 DOM 全屏，权限拒绝或不支持时改为网页全屏。锁定竖屏时只旋转一层 | 地址栏高度不当成状态栏。旋转舞台或整个页面时，触控、字幕、弹窗与视频保持同一坐标 | 舞台内弹幕层 |
| 桌面浏览器、Windows 和 macOS 桌面壳 | 网页铺满与原生全屏分开。支持 DOM 时放大播放区域，缺少 DOM 能力时仅桌面壳可请求 Tauri 窗口全屏 | 桌面壳连接远端仍是桌面宿主。普通浏览器不能调用 Tauri | 舞台内弹幕层 |
| 本地桌面交给 mpv、系统画中画、外部播放器 | 独立窗口由相应播放器或系统管理 | 不把外部窗口当作 WebPlayer 全屏。mpv 接管时关闭播放页，在线租约遵循交接流程 | mpv 用 ASS 副字幕，画中画和外部播放器不显示 |

媒体库直放、服务端转封装、原生 HLS 和 hls.js 从 [player-route.ts](../../src/features/library/player-route.ts) 进入播放页。在线选源、换源和连播经过 [OnlineMedia](../../src/features/online/online-media.tsx)。两者共享舞台与工具栏。Docker 只决定内容服务位置。调整编解码、缓存、倍速或拖动进度时，保留显示策略和手势坐标。

## 不随页面重构改变的行为

- 弹幕层挂在 `[data-player-stage]` 内，画在视频之上、手势层之下，带 `pointer-events-none`。视频固定为舞台最底层（`z-index: -1`），调过亮度也不能盖住弹幕。ASS 字幕画在弹幕之上。不要为某个宿主单独移动或缩放弹幕层，全屏、旋转和网页全屏都随舞台变化。弹幕由合成器移动，不要改回逐帧重画，也不要给弹幕动画设 `playbackRate`。细节见 [ADR 0011](adr/0011-danmaku.md)。
- 详情页选源沿用当前主题和半透明遮罩。iOS 主屏幕下只改挂在 body 直属节点的选源遮罩，保留 data-source-overlay 和 [globals.css](../../src/styles/globals.css) 中的对应选择器。播放中换源不得用遮罩颜色覆盖播放器黑底。
- 手机网页进入播放页即黑，退出全屏仍黑。平板普通布局跟随主题，进入沉浸布局变黑。关闭后按当前主题恢复。保留 index.html 的 viewport-fit=cover、Apple 主屏幕声明和默认状态栏样式。主题变化由 syncBrowserChrome 读取 data-player-black，禁止另设竞争写入点。
- iOS 26 起，主屏幕网页顶部没有合格的固定元素时，系统会模糊状态栏和页面顶部。index.html 的 data-status-tint 是不绘制内容的取色条，只在 iOS 和 iPadOS 主屏幕启用。iPhone 上颜色跟随 theme-color，选源时变暗，播放时为黑。iPad 固定为黑：WebKit 只在小屏设备上允许点按之后重新取色（`defaultTopContentInsetBackgroundCanChangeAfterScrolling`），iPad 跟随主题会在浅色主题全屏播放时留下白边，移除取色条又会让模糊回来。不要改用 black-translucent，也不要用 env(safe-area-inset-top) 撑高它，该值在默认状态栏样式下是 0。
- 切集和换源保留全屏，关闭播放、后台中断后重开不继承网页全屏。触屏网页全屏只压一条历史，Esc、按钮、系统返回每次只退出一层。过期的全屏请求不得改变新会话。
- 全屏和页内都只保留可隐藏工具栏中的进度条。保留选集卡片的观看进度。

## 回归

1. 运行 `npm run test:playback` 和 `npm run build`。前者直接加载生产策略，覆盖宿主选择、互斥、主题和像素边界。
2. 用带清晰边框、可拖动、长于 30 秒的自制 MP4 运行 `python3 tests/playback/server.py /path/to/clip.mp4`。逐个打开下列本地路径，在服务终端检查 passed 和 failed。

| 路径 | 验证 |
|---|---|
| `http://127.0.0.1:18741/#/library/item?title=Fixture` | 页内、网页全屏、进度条、切集。另测真实 DOM 全屏和系统退出 |
| `http://127.0.0.1:18741/?fullscreen=1#/library/item?title=Fixture` | 触屏竖屏，模拟拒绝、按钮退出、Esc、一次返回、页面恢复重开 |
| `http://127.0.0.1:18741/?picker=1#/anime/7` | iPhone 主屏幕浅色主题，取消、重新选源、播放和全屏 |
| `http://127.0.0.1:18741/?danmaku=1#/library/item?title=Fixture` | 弹幕绘制与移动、暂停冻结、拖动重排、网页全屏、发送、开关。触屏另测拒绝全屏后旋转对齐和弹幕面板 |

3. 涉及布局或颜色时保留系统栏截图。测量有效画面到物理屏幕两边的距离，锁定竖屏时按观看方向计入左侧状态栏。模拟视口或检查 meta 不能证明系统栏实际颜色。覆盖 iPhone 主屏幕、iPad 横竖屏、Android Chrome 手机和平板，另按 [Android 指南](android.md) 构建并从正常选源入口检查 APK。桌面改动另查窗口退出及 mpv 接管。
