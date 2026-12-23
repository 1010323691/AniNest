import { useQuery, useQueryClient, type QueryKey, type UseQueryOptions } from "@tanstack/react-query";
import type { AppError } from "@/types/app";
import type { Freshness } from "@/hooks/useCacheFirst";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { AnimeDetail } from "@/types/anime";
import type { PlayCatalog } from "@/types/online";

/** 后端按 cacheFirst 返回的单部番资料；旧版服务端没有这两个字段，按最新处理 */
interface Snapshot {
  fetchedAt?: number;
  stale?: boolean;
}

/**
 * 本地资料先显示：先取本地已有的（不论新旧），过期或不完整时在后台更新一次，完成后重读本地结果。
 * 更新要访问 Bangumi，可能等很久也可能失败，都不影响已经显示的内容。
 * 更新结果不直接写进页面：等待期间追番状态、观看进度可能已经变了，重读才不会被旧快照盖掉
 */
function useLocalFirst<T extends Snapshot>(
  key: QueryKey,
  load: (cacheFirst: boolean, signal?: AbortSignal) => Promise<T>,
  options: Pick<UseQueryOptions<T, AppError>, "enabled" | "staleTime" | "retry">,
) {
  const client = useQueryClient();
  const query = useQuery<T, AppError>({ queryKey: key, queryFn: () => load(true), ...options });
  const stale = options.enabled !== false && query.data?.stale === true;
  const latest = useQuery<T, AppError>({
    // 不能以 key 开头：否则重读本地结果时会连带再更新一遍
    queryKey: ["latest", ...key, query.data?.fetchedAt],
    // 离开页面就中止：更新可能要等一分钟，留着会占满浏览器对同一主机的连接，后面的本地读取与视频都要排队
    queryFn: async ({ signal }) => {
      const data = await load(false, signal);
      void client.invalidateQueries({ queryKey: key, exact: true });
      return data;
    },
    enabled: stale,
    staleTime: Infinity,
    // 离开页面就忘掉这次结果：再打开时重新更新，刚失败过的由后端拦下，不会反复等超时
    gcTime: 0,
    retry: false,
  });
  const freshness: Freshness = !stale ? "fresh" : !latest.isFetching && (latest.isError || latest.data?.stale) ? "failed" : "refreshing";
  return { query, freshness };
}

/** 手动重试一部番：详情与播放目录的后台更新一起重来 */
export function useRetryAnimeFetch(id: number) {
  const client = useQueryClient();
  return async () => {
    // 旧版服务端没有这个命令，照样重新请求
    await ipc.retryAnimeFetch(id).catch(() => undefined);
    await client.refetchQueries({ predicate: (q) => q.queryKey[0] === "latest" && q.queryKey[2] === id, type: "active" });
  };
}

export function useAnimeDetail(id: number, options: { enabled: boolean; staleTime?: number }) {
  // 本地什么都没有时才会等网络，后端已按需重试过
  return useLocalFirst<AnimeDetail>(queryKeys.anime(id), (cacheFirst, signal) => ipc.getAnime(id, cacheFirst, signal), { retry: false, ...options });
}

export function usePlayCatalog(animeId: number, enabled: boolean) {
  return useLocalFirst<PlayCatalog>(queryKeys.playCatalog(animeId), (cacheFirst, signal) => ipc.getPlayCatalog(animeId, cacheFirst, signal), { enabled, staleTime: 30_000 }).query;
}
