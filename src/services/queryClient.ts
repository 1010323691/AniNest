import { QueryClient } from "@tanstack/react-query";

const NO_RETRY_KEYS = new Set<unknown>(["bangumiUnreachable", "bangumiSearchDown"]);

export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      // 本地 IPC 数据由后端主动推送或变更后更新，不需要窗口聚焦重取。
      refetchOnWindowFocus: false,
      // 官方 Bangumi 连不上（又没有备用源）、官方搜索接口异常（v0 与 p1 都已试过）时重试只是再等一轮超时：直接报错，界面立即提示
      retry: (failures, error) => failures < 1 && !NO_RETRY_KEYS.has((error as { key?: unknown } | null)?.key),
      staleTime: 30_000,
    },
  },
});

export const queryKeys = {
  settings: ["settings"] as const,
  watchStatus: ["watch-status"] as const,
  playCatalog: (animeId: number) => ["play-catalog", animeId] as const,
  danmakuAll: ["danmaku"] as const,
  danmaku: (animeId: number, episodeKey: string) => ["danmaku", animeId, episodeKey] as const,
  cloudStatus: ["cloudStatus"] as const,
  cloudSync: ["cloudSync"] as const,
  heldDownloads: ["heldDownloads"] as const,
  appInfo: ["app-info"] as const,
  calendar: ["calendar"] as const,
  sourceStatus: ["source-status"] as const,
  season: (year: number, season: number) => ["season", year, season] as const,
  banners: (ids: number[]) => ["banners", ...ids] as const,
  search: (keyword: string) => ["search", keyword] as const,
  anime: (id: number) => ["anime", id] as const,
  subscriptions: ["subscriptions"] as const,
  releases: (subscriptionId: number) => ["releases", subscriptionId] as const,
  downloads: ["downloads"] as const,
  library: ["library"] as const,
  libraryFiles: (animeId: number | null, title: string) => ["library-files", animeId, title] as const,
};
