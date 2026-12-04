import { useEffect } from "react";
import { useMutation, useQuery, useQueryClient, type QueryKey } from "@tanstack/react-query";
import { ipc } from "@/services/ipc";
import type { AppError } from "@/types/app";
import type { Cached, FetchMode, ListProgress } from "@/types/anime";

/** 与后端 FORCE_MIN_AGE 一致 */
const FORCE_MIN_AGE_SECS = 5 * 60;

export type Freshness = "fresh" | "refreshing" | "failed";

/**
 * 缓存优先的列表：先显示后端缓存（不论新旧，立即可见）；缓存超过更新周期时再请求一次最新数据并替换。
 * 后端只在缓存过期时才访问外部接口，所以不会增加访问量。
 * 另提供手动更新（后端在缓存超过 5 分钟时才真正请求），以及获取过程中的进度（只查本机，不访问外部接口）。
 */
export function useCacheFirst<T>(key: QueryKey, progressKey: string, load: (mode: FetchMode) => Promise<Cached<T>>) {
  const client = useQueryClient();
  const query = useQuery<Cached<T>, AppError>({ queryKey: key, queryFn: () => load("cached"), staleTime: 10 * 60_000 });
  const stale = query.data?.stale === true;
  const latest = useQuery<Cached<T>, AppError>({
    queryKey: [...key, "latest", query.data?.fetchedAt],
    queryFn: () => load("refresh"),
    enabled: stale,
    staleTime: Infinity,
    retry: false,
  });
  // key 每次渲染都是新数组，按内容比较
  const keyId = JSON.stringify(key);
  const manual = useMutation<Cached<T>, AppError>({
    mutationFn: () => load("force"),
    onSuccess: (data) => client.setQueryData(JSON.parse(keyId) as QueryKey, data),
  });
  const { reset } = manual;
  // 切换列表时清掉上一个列表的手动更新状态
  useEffect(() => reset(), [keyId, reset]);
  // 拿到最新数据后替换缓存条目
  useEffect(() => {
    if (latest.data) client.setQueryData(JSON.parse(keyId) as QueryKey, latest.data);
  }, [latest.data, client, keyId]);

  const updating = manual.isPending || (stale && !latest.isError && !latest.data?.stale);
  const busy = query.isPending || updating;
  const progress = useQuery<ListProgress | null, AppError>({
    queryKey: ["list-progress", progressKey],
    queryFn: () => ipc.getListProgress(progressKey),
    enabled: busy,
    refetchInterval: 500,
    gcTime: 0,
  });

  // 手动更新时后端在请求失败时会退回旧缓存：拿回来的数据比点击时早 5 分钟以上就说明没更新成功
  const manualFailed =
    manual.isError || (manual.data !== undefined && manual.data.fetchedAt < manual.submittedAt / 1000 - FORCE_MIN_AGE_SECS);
  // 手动更新的结果优先；最新数据到手但还没替换进来的那一刻仍算「正在获取」；只有请求失败或后端只能给出旧数据才算失败
  const freshness: Freshness = updating
    ? "refreshing"
    : manualFailed || (stale && (latest.isError || latest.data?.stale))
      ? "failed"
      : "fresh";
  return {
    query,
    freshness,
    busy,
    progress: busy ? (progress.data ?? null) : null,
    refreshNow: () => manual.mutate(),
  };
}
