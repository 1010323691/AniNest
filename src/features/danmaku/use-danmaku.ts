import { useCallback, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { DanmakuComment } from "./danmaku-layout";

const EMPTY: DanmakuComment[] = [];

const same = (a: DanmakuComment, b: DanmakuComment) => a.time === b.time && a.text === b.text && a.mode === b.mode && a.color === b.color;

/**
 * 一集的弹幕。剧集键：在线取会话里的键，媒体库取 `ep:集号`；没有番剧或集号时不加载。
 * 刚发的弹幕单独记着并合进列表（带框）：不写进查询缓存，免得被还在路上的旧结果覆盖，
 * 也不会在弹幕关闭时占住缓存、让打开后取不到远端弹幕
 */
export function useDanmaku(animeId: number | null | undefined, episodeKey: string | null, enabled: boolean) {
  const ready = !!animeId && !!episodeKey;
  const scope = `${animeId ?? 0}|${episodeKey ?? ""}`;
  const [sent, setSent] = useState<{ scope: string; list: DanmakuComment[] }>({ scope, list: [] });
  const query = useQuery({
    queryKey: queryKeys.danmaku(animeId ?? 0, episodeKey ?? ""),
    queryFn: () => ipc.getDanmaku(animeId!, episodeKey!),
    enabled: ready && enabled,
    // 后端按播出时间分档缓存；前端同一集短时间内不重复取
    staleTime: 10 * 60_000,
    retry: false,
  });
  const send = useCallback(
    /** 返回后端保存的那条（`source` 为 local 表示只存在本机） */
    async (c: Omit<DanmakuComment, "own">): Promise<DanmakuComment | null> => {
      if (!ready) return null;
      const saved = await ipc.sendDanmaku(animeId!, episodeKey!, c);
      setSent((prev) => ({ scope, list: [...(prev.scope === scope ? prev.list : []), { ...saved, own: true }] }));
      return saved;
    },
    [animeId, episodeKey, ready, scope],
  );
  const fetched = query.data?.comments ?? EMPTY;
  const own = sent.scope === scope ? sent.list : EMPTY;
  // 后端列表里也有这几条（本地弹幕），去掉后换成带框的
  const comments = useMemo(() => (own.length === 0 ? fetched : [...fetched.filter((c) => !own.some((o) => same(o, c))), ...own]), [fetched, own]);
  return { comments, ready, send };
}

/** 播放页当前这一集的剧集键 */
export function danmakuEpisodeKey(sessionKey: string | null | undefined, libraryEpisode: number | null | undefined): string | null {
  if (sessionKey) return sessionKey;
  return libraryEpisode != null && Number.isFinite(libraryEpisode) ? `ep:${libraryEpisode}` : null;
}
