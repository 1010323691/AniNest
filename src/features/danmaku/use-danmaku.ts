import { useCallback } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { DanmakuList } from "@/types/danmaku";
import type { DanmakuComment } from "./danmaku-layout";

const EMPTY: DanmakuComment[] = [];

/** 一集的弹幕。剧集键：在线取会话里的键，媒体库取 `ep:集号`；没有番剧或集号时不加载 */
export function useDanmaku(animeId: number | null | undefined, episodeKey: string | null, enabled: boolean) {
  const client = useQueryClient();
  const ready = !!animeId && !!episodeKey;
  const query = useQuery({
    queryKey: queryKeys.danmaku(animeId ?? 0, episodeKey ?? ""),
    queryFn: () => ipc.getDanmaku(animeId!, episodeKey!),
    enabled: ready && enabled,
    // 后端按播出时间分档缓存；前端同一集短时间内不重复取
    staleTime: 10 * 60_000,
    retry: false,
  });
  const send = useCallback(
    async (c: Omit<DanmakuComment, "own">) => {
      if (!ready) return;
      const saved = await ipc.sendDanmaku(animeId!, episodeKey!, c);
      client.setQueryData<DanmakuList>(queryKeys.danmaku(animeId!, episodeKey!), (old) => ({
        status: old?.status ?? "unconfigured",
        comments: [...(old?.comments ?? []), { ...saved, own: true }],
      }));
    },
    [animeId, episodeKey, ready, client],
  );
  return { comments: query.data?.comments ?? EMPTY, ready, send };
}

/** 播放页当前这一集的剧集键 */
export function danmakuEpisodeKey(sessionKey: string | null | undefined, libraryEpisode: number | null | undefined): string | null {
  if (sessionKey) return sessionKey;
  return libraryEpisode != null && Number.isFinite(libraryEpisode) ? `ep:${libraryEpisode}` : null;
}
