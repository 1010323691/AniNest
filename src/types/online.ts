import type { SubtitleTrack } from "@/types/library";

/** 剧集级观看进度（同番同集在本地播放、mpv、在线播放之间共用） */
export interface EpisodeProgress {
  position: number;
  duration: number | null;
  finished: boolean;
  updatedAt: string;
}

/** 番剧播放目录里的一集；`key` 是规范剧集键（`ep:12`、`ep:12.5`、`sp:1`） */
export interface PlayEpisode {
  key: string;
  kind: "ep" | "sp";
  number: number;
  bgmEpisodeId: number | null;
  title: string;
  airdate: string | null;
  aired: boolean;
  /** 正式库索引中的本地版本，点播时再确认可读性 */
  localMediaId: number | null;
  localVersions: number;
  progress: EpisodeProgress | null;
}

export interface PlayCatalog {
  animeId: number;
  episodes: PlayEpisode[];
  chaptersOk: boolean;
  needsLookup: boolean;
  /** 继续观看的剧集 */
  resumeKey: string | null;
  subscribed: boolean;
  /** 同 AnimeDetail：旧版服务端没有 */
  fetchedAt?: number;
  stale?: boolean;
}

export type MatchState = "single" | "batch" | "needsReview";

export interface Candidate {
  id: string;
  title: string;
  group: string | null;
  episode: number | null;
  epTo: number | null;
  isBatch: boolean;
  resolution: string | null;
  subtitle: string | null;
  subFormat: string | null;
  codec: string | null;
  source: string | null;
  version: number;
  publishedAt: string | null;
  size: number | null;
  site: string | null;
  alsoOn: string[];
  trusted: boolean;
  matchState: MatchState;
  recommended: boolean;
  hasHash: boolean;
  /** 同一字幕组在本次查询里能找到的正篇集数区间；旧版服务端没有此字段 */
  groupEpisodes?: [number, number][];
}

/** `searching`：还没有可选资源，仍有来源在查询 */
export type CandidateStatus = "ok" | "partial" | "allFailed" | "empty" | "searching";

export interface SourceReport {
  site: string | null;
  name: string;
  ok: boolean;
  /** 还在查询（未返回的来源不算成功也不算失败）；旧版服务端没有此字段 */
  pending?: boolean;
  items: number;
}

export interface CandidateList {
  status: CandidateStatus;
  candidates: Candidate[];
  sources: SourceReport[];
  fetchedAt: number;
  /** 还有来源在后台查询：继续轮询，把新查到的资源补进列表；旧版服务端没有此字段 */
  pending?: boolean;
}

export type PlayTarget = { kind: "local"; mediaId: number } | ({ kind: "candidates" } & CandidateList) | { kind: "libraryOnly" };

export type StreamPhase = "metadata" | "selectFile" | "buffering" | "ready" | "complete" | "failed" | "ended";

export interface StreamFileOption {
  index: number;
  path: string;
  size: number;
  episode: number | null;
}

export interface LeaseView {
  /** 宿主时间（微秒），作为播放进度序号的基准 */
  hostTimeUs: number;
  playbackId: string;
  token: string;
  phase: StreamPhase;
  reason: string | null;
  message: string | null;
  animeId: number;
  episodeKey: string;
  title: string;
  file: StreamFileOption | null;
  options: StreamFileOption[];
  bufferedAhead: number;
  verifiedBytes: number;
  downloadRate: number;
  peers: number;
  seeds: number;
  subtitles?: SubtitleTrack[];
}

export type StreamStart = { kind: "local"; mediaId: number } | { kind: "stream"; lease: LeaseView };

export interface ProbeItem {
  candidateId: string;
  state: "pending" | "connecting" | "testing" | "measured" | "timeout" | "skipped" | "history";
  rate: number;
  peers: number;
  seeds: number;
  margin: number | null;
  ready: boolean;
  complete?: boolean;
  noProgress?: boolean;
  uploadRate?: number;
  firstMs: number | null;
  unsupported?: boolean;
  warming?: boolean;
  recommended: boolean;
  ageSecs: number | null;
}

export interface ProbeSnapshot {
  probeId: string;
  batch?: number;
  batches?: number;
  elapsedSecs?: number;
  done: boolean;
  items: ProbeItem[];
}
