# ADR 0010：在线追番模式与边下边播

- 状态：已接受（2026-12-11）

## 背景

资源库模式要求先下载、整理入库才能看。不想占用媒体库空间、只想「点开就看」的用户需要另一种用法：追番只记录订阅，看哪集临时选资源边下边播。两种模式必须共用同一宿主的订阅与观看进度，并能随时切换而不丢数据、不误下载。

## 决策

### 业务模式与自动下载闸门

- `settings.general.watchMode`（`library` / `online`）与 `settings.storage.dirsConfirmed` 决定宿主统一的闸门（`core/policy.rs::Gate`）：只有资源库模式且目录已确认、可写（容器内还要求 `ANINEST_MEDIA_DIR` 是挂载点）时开放。
- 闸门关闭时：不入队、不派发、不自动选版 / 洗版 / 换源 / 整理；已派发的任务打 `policy_paused` 暂停（用户显式暂停不受影响），闸门重新开放后恢复并重评。下载专属的手动操作由后端拒绝（`onlineModeDownload`）。
- 长篇（超过 25 集）且 `range_confirmed = 0` 的订阅不自动补旧集。

### 剧集级共享进度

`episode_progress(anime_id, episode_key)`，`episode_key` 为 `ep:12` / `ep:12.5` / `sp:1`（`library/progress.rs`）。本地播放（`playback_history`）与在线播放双向同步；写入带客户端单调序号 `seq`，旧序号不覆盖新序号；已看为粘性，普通进度存档不会把已看复位。「已下 / 未看」只按正式库集合与共享已看的交集计算。

### 逐集候选

`online/candidates.rs` 复用追番的批次匹配（`match_batches`），查询全部启用站点与该番自定义 RSS，结果不写 `release` 表；同 info hash 或同站 guid 归并，10 分钟快照缓存，键含站点配置与解析器版本。候选 ID 是番剧 + hash（或站点 + guid）的摘要，创建会话时服务端按最新快照重新解析，前端不能伪造来源。

### 在线会话（`online/stream.rs`）

- 独立的 libtorrent 会话（`downloader/lt/stream.rs`）：随机端口、不做端口映射；加入时 `default_dont_download`，只取元数据，选定文件后才给该文件和配对外挂字幕设优先级。
- 租约（`playback_id` + 读取凭据）：所有者为「宿主会话范围 + 客户端 ID」（服务端按登录 Cookie 摘要，桌面本地为 `local`），心跳 15 s，90 s 无心跳回收；登出撤销该会话的租约，改密撤销全部，宿主退出先撤销再停内核。
- 读取只交付已通过分片校验的字节：`/api/stream/{id}/{token}/media` 支持 GET / HEAD / Range（206 / 416），发头前等首段最多 20 s，等不到返回 503 + `Retry-After`；发头后每块最多等 60 s，超时中止连接（不按正常 EOF 结束），由播放器带 Range 重连。
- 优先级：起播阶段先取文件头尾各 4 MiB（容器头、MP4 尾置 moov / MKV Cues），之后以播放器实际请求的字节位置为窗口（48 MiB），多个租约轮流取分片、总 deadline 不超过 160 片。
- 并发上限：4 个种子、12 个租约。缓存：`cache/online-stream` 下按来源分目录、带标记文件，总量 20 GiB、至少保留 2 GiB 空闲、闲置 24 h 回收，只清理带标记且不在用的目录。
- 带宽：在线会话活跃时分走设置上限的大部分（下载保留 1/4 且不少于 64 KiB/s 给资源库，上传保留 1/2），不活跃时归还。

### 播放端

- 前端统一入口 `usePlayEpisode`：宿主先新鲜检查正式文件，命中走原播放链路；否则（在线模式）打开选源面板。
- 在线播放与资源库共用 WebPlayer 的布局、选集和控制栏。`features/online/online-media.tsx` 管理在线媒体，进入「可播」后才设置媒体地址；网络错误先查会话状态，暂缺按退避重连并恢复位置，过期提示重新选源。换源时保留原租约，浏览器验证替代源可加载后才释放原租约。
- 桌面本地遇到浏览器不能播的封装（macOS 上的 MKV）、解码失败或开着画质增强时，`play_stream_external` 把租约原子转交给 mpv（`player/session.rs::play_stream`），之后心跳、进度与退出释放都由宿主管理；启动失败时交回。
- 远程客户端的本机媒体代理转发 `/api/stream/*`（GET / HEAD、Range、`Retry-After`）。

### 导出

完整 JSON 导出升级为第 2 版，增加 `episodes`（剧集级进度）；读取第 1 版时为空。

## 未覆盖 / 限制

- 在线来源没有完整文件：不做 MKV → HLS 转封装、内封字幕抽取与音轨转码；WebKit 上的 MKV 只能交给 mpv（桌面本地）或提示换源。
- 实际边下边播的平台播放器验证（WebView2、WKWebView、iOS Safari、mpv）需要真机与受控种子，自动化测试只覆盖调度、Range 与租约逻辑。
