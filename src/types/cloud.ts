import type { AppError } from "./app";

/** 追番与进度的账号同步状态 */
export interface CloudSyncStatus {
  enabled: boolean;
  syncing: boolean;
  /** 上次成功的时间（Unix 毫秒） */
  lastSyncedAt: number | null;
  error: AppError | null;
  /** 这台设备之前同步的是另一个账号：等用户决定要不要合并 */
  previousAccount: string | null;
}

/** 从账号同步来、还没确认在这台设备上下载的番 */
export interface HeldItem {
  id: number;
  animeId: number;
  name: string;
  cover: string | null;
  /** 已播出、还没有的集数；推算不出播了几集时为 null */
  episodes: number | null;
  /** 其中没看过的 */
  unwatched: number | null;
  /** 估算的每集大小（字节） */
  episodeSize: number;
  /** 长番要先选下载范围 */
  needsRange: boolean;
  /** 其他设备上用了自定义 RSS，这台设备要重新填 */
  customFeed: boolean;
}

export interface HeldDownloads {
  items: HeldItem[];
  storageReady: boolean;
  /** 下载目录所在磁盘的可用空间；查不到时为 null */
  downloadFree: number | null;
  /** 媒体库在另一块磁盘时，那块磁盘的可用空间 */
  libraryFree: number | null;
  /** 整理时会复制一份：同一块磁盘要占两倍 */
  doubled: boolean;
}
