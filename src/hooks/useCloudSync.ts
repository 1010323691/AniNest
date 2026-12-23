import { useEffect } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCloudStatus } from "@/hooks/useCloudStatus";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { isAndroid, isDesktopLocal } from "@/services/runtime";
import type { AppError } from "@/types/app";
import type { CloudSyncStatus } from "@/types/cloud";

/** 回到前台时最多这么久同步一次 */
const KICK_MS = 30_000;

export function useCloudSyncStatus() {
  const signedIn = useCloudStatus().data?.account != null;
  return useQuery<CloudSyncStatus | null, AppError>({ queryKey: queryKeys.cloudSync, queryFn: ipc.cloudSyncStatus, enabled: signedIn, staleTime: 0 });
}

/** 开关、立即同步、合并到新账号：都返回最新状态，直接写回缓存 */
export function useCloudSyncAction<V = void>(run: (value: V) => Promise<CloudSyncStatus | null>) {
  const qc = useQueryClient();
  return useMutation<CloudSyncStatus | null, AppError, V>({
    mutationFn: run,
    onSuccess: (status) => qc.setQueryData(queryKeys.cloudSync, status),
    // 失败原因记在状态里，和后台同步失败显示在同一处
    onSettled: () => void qc.invalidateQueries({ queryKey: queryKeys.cloudSync }),
  });
}

/** 登录后，回到前台就同步一次：换设备接着看时不用等后台的下一轮。挂在应用根部一次即可 */
export function useCloudSyncEvents() {
  const qc = useQueryClient();
  const supported = isAndroid || isDesktopLocal();
  useTauriEvent("cloud-sync-changed", () => {
    void qc.invalidateQueries({ queryKey: queryKeys.cloudSync });
    // 同步时可能发现登录已失效
    void qc.invalidateQueries({ queryKey: queryKeys.cloudStatus });
  });
  const signedIn = useCloudStatus().data?.account != null;
  useEffect(() => {
    if (!supported || !signedIn) return;
    let last = Date.now();
    const kick = () => {
      if (document.visibilityState !== "visible" || Date.now() - last < KICK_MS) return;
      last = Date.now();
      // 失败由后台稍后重试，状态显示在账号页
      ipc.cloudSyncNow().catch(() => undefined);
    };
    document.addEventListener("visibilitychange", kick);
    window.addEventListener("focus", kick);
    return () => {
      document.removeEventListener("visibilitychange", kick);
      window.removeEventListener("focus", kick);
    };
  }, [supported, signedIn]);
}
