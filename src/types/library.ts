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
  createdAt: string;
  completedAt: string | null;
  animeTitle: string | null;
  cover: string | null;
  /** 订阅下载的单集任务：可以「重置导入」 */
  resettable: boolean;
}

export interface DownloadOverview {
  engine: EngineStatus;
  tasks: DownloadTask[];
  downloadSpeed: number;
  uploadSpeed: number;
  freeSpace: number | null;
}

export interface LibraryEntry {
  animeId: number | null;
  title: string;
  cover: string | null;
  episodes: number;
  watched: number;
  totalSize: number;
  lastAdded: string;
  lastPlayed: string | null;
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
  addedAt: string;
  position: number | null;
  duration: number | null;
  finished: boolean | null;
  /** 最近一次播放的时间，没播过为空 */
  playedAt: string | null;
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
}

export interface CorrectionTarget {
  animeId: number;
  title: string;
  episode: number;
  path: string;
}

export interface CorrectionPreview {
  mediaId: number;
  oldTitle: string;
  oldEpisode: number;
  oldPath: string;
  target: CorrectionTarget | null;
  status: "matched" | "unverified" | "insufficient";
}
