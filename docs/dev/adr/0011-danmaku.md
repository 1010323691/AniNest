# ADR 0011：弹幕

- 状态：已接受（2026-12-19）

## 背景

用户希望看番时有弹幕，但 AniNest 不提供服务器。远端弹幕只能借助公开的弹幕网络。播放端又分为 WebPlayer（桌面、网页、Docker、远程客户端、Android 独立版）、mpv 接管、系统画中画和外部播放器，显示方式需要统一。

## 决策

### 来源

- 远端弹幕只读接入「[弹弹play开放弹幕网络](https://www.dandanplay.com/)」。用 `GET /api/v2/bangumi/bgmtv/{subjectId}` 把 Bangumi 条目映射到弹弹play剧集，再用 `GET /api/v2/comment/{episodeId}?withRelated=true&chConvert=1` 拉取弹幕。请求带签名头 `X-AppId`、`X-Timestamp`、`X-Signature = base64(sha256(AppId + Timestamp + Path + AppSecret))`。
- 集号映射：`ep:N` 先按弹弹play的 `episodeNumber` 匹配，匹配不到时改用 Bangumi 分集的 `sort` 再试一次。`sp:*` 暂不映射。
- 凭据通过 `ANINEST_DANDANPLAY_APP_ID`、`ANINEST_DANDANPLAY_APP_SECRET` 在构建时注入（`option_env!`），运行时同名环境变量可覆盖。缺少凭据时 `get_danmaku` 返回 `unconfigured`，只显示本地弹幕。Docker 用 BuildKit secret 传入，凭据不留在构建历史里，也不入库。凭据会编进发布的程序，能被提取，这是客户端直连弹弹play的固有代价；被滥用时更换 AppSecret 并重新发版。
- 用户发送的弹幕只写入本地表 `danmaku_local`，不上传，界面也不区分本地与远端。弹弹play的用户登录和发送接口不对新应用开放，因此不接。

### 缓存与数据

- 远端结果存在 `danmaku_cache(key, body, fetched_at, viewed_at)` 中，键为 `map:{animeId}` 和 `ep:{episodeId}`。
  - 映射：有对应条目缓存 7 天，没有对应条目缓存 1 天。
  - 弹幕按播出日期分档：2 天内 1 小时、30 天内 4 小时、更早 3 天、日期未知 4 小时。
  - 同一键的并发请求只发一次；请求失败时退回旧副本。
  - 启动时删除 7 天未读取的缓存行。
- `danmaku_local` 是用户数据，永不清理。导出格式升到 v3 后包含这张表，导入时用 `INSERT OR IGNORE` 去重；缓存表不导出。
- Android 独立版的 `get_danmaku` 与选源请求一样，离开前台或失活时取消。计费网络下不另限流：只在播放且弹幕开启时按集拉取，同一集按缓存档期复用，流量远小于视频本身。`send_danmaku` 只写本机数据库。

### 显示

| 播放端 | 方式 |
|---|---|
| 所有经 WebPlayer 的入口，含 Android 独立版 | `[data-player-stage]` 内的弹幕层（`features/danmaku`），每条弹幕一张小画布，全屏、旋转和网页全屏都随舞台变化 |
| 桌面本地 mpv 接管（资源库与在线） | 生成 ASS 文件（`danmaku/ass.rs`），用 `sub-add` 加入后设为 `secondary-sid`，同时设 `secondary-sub-ass-override=no`；按 B 键开关 |
| 系统画中画、外部播放器 | 不显示 |

- 布局是确定的纯函数：滚动弹幕横穿 8 秒，顶部和底部弹幕停留 4 秒，行高为字号的 1.25 倍；按显示区域内的轨道贪心分配，放不下就丢弃。某一时刻的画面只取决于该时刻，因此拖动、倍速和暂停都不需要特殊处理。mpv 的 ASS 使用同一组参数，按 1920×1080、默认设置排版。
- 时钟以 `<video>` 为准：播放中按 `performance.now() × 倍速` 在两次 `timeupdate` 之间插值，遇到真实的暂停、拖动或缓冲时冻结。Android 独立版的 `<video>` 已被改写为原生 Media3 快照（每 300 ms 更新一次），三端共用同一套代码。
- 移动交给浏览器的合成器（`danmaku-stage.ts`）：每条弹幕只画一次，之后由 Web Animations 的 `transform` 匀速移动，主线程忙（解复用、字幕、界面刷新）时也不掉帧。最初的做法是每帧在一张大画布上重画全部文字，主线程一忙弹幕就跟着卡。舞台按自己的时间匀速走，与播放时间相差 60 ms 以内不动，超过时以 4% 的快慢追回，超过 250 ms 才重排。
- 倍速折算进动画时长，动画的 `playbackRate` 必须保持 1。不等于 1 时 WebKit 会把动画退回主线程，而 iPhone 的常速是 1.000001（见 [ADR 0008](0008-unified-player.md)）。
- 层级从下到上：视频、弹幕、ASS 字幕（JASSUB）、手势层与控制栏。舞台用 `isolate`，视频固定为 `z-index: -1`。不要改回靠「视频不定位」来排序：触屏调亮度会给视频加 `filter`，视频因此自成层叠上下文，盖住弹幕，只在黑边里露出来。
- 设置只有四项，存在本机 localStorage 的 `aninest.danmaku` 中：开关、不透明度、显示区域（默认上方 3/4，避开底部字幕）、字号。mpv 读不到这些设置，按默认值显示。

## 后果

- 不自建服务器，远端弹幕的可用性取决于弹弹play。没有凭据的构建只有本地弹幕。
- 本地弹幕只在发送它的宿主上可见。服务端部署时，所有连到该服务端的客户端共享同一份本地弹幕。
- 手机发送入口参照 B 站：竖屏在视频下方，横屏在底栏；平板网页未全屏时也在底栏。各端底栏里的输入框都按整行居中（`centered-bar.tsx`），电脑端播放区太窄、正中放不下时单独占一行。输入条挂在 `document.fullscreenElement` 或 body 上，按设备真实方向显示，与系统键盘方向一致。Android 独立版的 WebView 不随键盘缩小（原生视频位置不动），由 MainActivity 通过 `ani-ime` 事件告知键盘高度。发送样式只有类型和颜色，没有字号，因为弹幕数据里没有字号字段。
