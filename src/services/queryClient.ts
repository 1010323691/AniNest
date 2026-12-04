import { QueryClient } from "@tanstack/react-query";

export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      // 本地 IPC 数据由后端主动推送或变更后更新，不需要窗口聚焦重取。
      refetchOnWindowFocus: false,
      retry: 1,
      staleTime: 30_000,
    },
  },
});

export const queryKeys = {
  settings: ["settings"] as const,
  appInfo: ["app-info"] as const,
  calendar: ["calendar"] as const,
  season: (year: number, season: number) => ["season", year, season] as const,
  search: (keyword: string) => ["search", keyword] as const,
  anime: (id: number) => ["anime", id] as const,
  subscriptions: ["subscriptions"] as const,
  releases: (subscriptionId: number) => ["releases", subscriptionId] as const,
  downloads: ["downloads"] as const,
  library: ["library"] as const,
  libraryFiles: (animeId: number | null, title: string) => ["library-files", animeId, title] as const,
  continueWatching: ["continue-watching"] as const,
};
