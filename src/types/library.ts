export type EngineStatus =
  | { state: "unavailable"; reason: string }
  | { state: "running"; version: string }
  | { state: "error"; message: string };

export type TaskState = "queued" | "downloading" | "paused" | "seeding" | "completed" | "error";

export interface DownloadTask {
  id: number;
  animeId: number | null;
  episode: number | null;
  title: string;
  state: TaskState;
  progress: number;
  size: number | null;
  downloaded: number;
  dlSpeed: number;
  upSpeed: number;
  eta: number | null;
  error: string | null;
  organized: boolean;
  /** 整理到媒体库失败或部分失败的原因 */
  organizeError: string | null;
  /** 整理提示，例如替换了同一集的旧文件 */
  organizeNote: string | null;
  /** 无人做种已自动换源；重试即改回这个版本（视同手动选择） */
  superseded: boolean;
  /** 下载停滞后追加了其他版本并行下载的来源（不再是选中的版本）；先下完的版本留下 */
  racing: boolean;
  /** 并行下载中：与之同时下载这一集的主任务 ID，界面合并为一个条目 */
  raceWith: number | null;
  /** 超出同时下载数，在下载内核中排队等待（state 仍为 downloading） */
  queued: boolean;
  /** 等待资源：长时间几乎没有进度，已让出同时下载名额，后台继续找资源，有速度后自动回到队列 */
  parked: boolean;
  /** 自动下载关闭（在线追番模式、保存位置不可用）时被暂停，恢复后自动继续；旧版服务端没有 */
  policyPaused?: boolean;
  /** 在线模式下取消追番后保留的任务：不再自动调度 */
  detached?: boolean;
  createdAt: string;
  completedAt: string | null;
  animeTitle: string | null;
  cover: string | null;
  /** 订阅下载的单集任务：可以「重置导入」 */
  resettable: boolean;
  /** 内核中的连接、做种与 tracker 状态；任务不在内核中时为空 */
  peers: PeerStats | null;
  /** 分享率（累计上传 / 大小） */
  ratio: number | null;
}

export type TrackerStatus = { state: "working"; url: string } | { state: "error"; message: string } | { state: "none" };

export interface PeerStats {
  /** 已连接的做种者数 */
  seeds: number;
  /** 已连接的 peer 总数（含做种者） */
  peers: number;
  /** tracker 汇报的整个种子群做种者 / 下载者数，未知为空 */
  swarmSeeds: number | null;
  swarmPeers: number | null;
  uploaded: number;
  seedingSecs: number;
  tracker: TrackerStatus;
}

export interface NetStatus {
  listenPort: number;
  listenError: string | null;
  mappedPort: number | null;
  mappingError: string | null;
  /** 收到过外部主动连接：端口可从外网访问 */
  reachable: boolean;
  /** 端口由 BT_PORT（Docker）决定，设置里的端口不生效 */
  portLocked: boolean;
}

export interface DownloadOverview {
  engine: EngineStatus;
  tasks: DownloadTask[];
  downloadSpeed: number;
  uploadSpeed: number;
  freeSpace: number | null;
  /** BT 监听端口与连通性；内核不可用时为空 */
  network: NetStatus | null;
}

export interface LibraryEntry {
  animeId: number | null;
  title: string;
  cover: string | null;
  episodes: number;
  watched: number;
  totalSize: number;
  trashPending?: boolean;
  lastAdded: string;
  lastPlayed: string | null;
  /** 还没看完的集（文件仍在） */
  unwatched: number;
  /** 上次观看之后新入库、还没播放过的集；从没看过的番为 0 */
  newEpisodes: number;
  /** 最近播放的那一集的集号；没播过或该文件没有集号时为空 */
  lastEpisode: number | null;
  /** 最近播放的那一集是否已看完 */
  lastFinished: boolean | null;
}

export interface MediaFile {
  id: number;
  animeId: number | null;
  title: string;
  episode: number | null;
  path: string;
  size: number;
  source: "download" | "import" | "scan";
  missing: boolean;
  trashPending?: boolean;
  addedAt: string;
  position: number | null;
  duration: number | null;
  finished: boolean | null;
  /** 最近一次播放的时间，没播过为空 */
  playedAt: string | null;
}

/** 网页版可用的字幕：外挂（x*）或内封（e*）；ass 用 JASSUB 渲染，vtt 用原生 <track> */
export interface SubtitleTrack {
  id: string;
  label: string;
  lang: string | null;
  format: "ass" | "vtt";
  embedded: boolean;
  default: boolean;
}

/** 播放页决定怎么取流要用的音轨信息 */
export interface MediaAudio {
  /** 主音轨的 Matroska CodecID（如 `A_EAC3`）；不是 MKV 或没有音轨时为空 */
  codec: string | null;
  /** 服务器能不能把音轨转成 AAC */
  canTranscode: boolean;
}

export interface SubtitleFonts {
  /** 服务器上的中文后备字体 */
  fallback: { name: string; url: string } | null;
  /** MKV 附带字体的地址 */
  attachments: string[];
}

/** 一集的片头、片尾区间（秒）；查不到时为空 */
export interface SkipTimes {
  op: [number, number] | null;
  ed: [number, number] | null;
}

export interface DirListing {
  path: string;
  parent: string | null;
  dirs: string[];
}

export interface ScanReport {
  added: number;
  missing: number;
  /** 导入时自动匹配到 Bangumi 条目的番剧数（只有导入会做） */
  matched: number;
  /** 导入后仍未识别、需要手动匹配的番剧数 */
  unmatched: number;
  /** 因为有了文件而自动追番的番剧数（追番会补齐缺的集） */
  followed: number;
}

