import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useSettings } from "@/hooks/useSettings";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { AppError, WatchStatus } from "@/types/app";
import type { WatchMode } from "@/types/settings";

/**
 * 业务模式与自动下载状态。旧版服务端没有 get_watch_status（返回 notFound）：
 * `unsupported` 为真，界面保持资源库功能并提示升级；请求失败或未登录单独显示，不误判为旧版
 */
export function useWatchStatus() {
  const q = useQuery<WatchStatus, AppError>({
    queryKey: queryKeys.watchStatus,
    queryFn: ipc.getWatchStatus,
    staleTime: 30_000,
    retry: (n, e) => e.code !== "notFound" && n < 2,
  });
  return { ...q, unsupported: q.error?.code === "notFound" };
}

/** 当前宿主已提交的业务模式（旧版服务端视为资源库模式） */
export function useWatchMode(): WatchMode {
  return useSettings().data?.general.watchMode ?? "library";
}

export const useIsOnlineMode = () => useWatchMode() === "online";

/** 同一宿主上其他客户端改了设置（例如切换业务模式）：重新读取。挂在应用根部一次即可 */
export function useSettingsEvents() {
  const qc = useQueryClient();
  useTauriEvent("settings-changed", () => {
    void qc.invalidateQueries({ queryKey: queryKeys.settings });
    void qc.invalidateQueries({ queryKey: queryKeys.watchStatus });
    void qc.invalidateQueries({ queryKey: queryKeys.heldDownloads });
    // 切换模式后下载降级提示、待下载推荐等与模式相关的数据重新取
    void qc.invalidateQueries({ queryKey: queryKeys.subscriptions });
    void qc.invalidateQueries({ queryKey: ["downgrade-offer"] });
    void qc.invalidateQueries({ queryKey: ["play-catalog"] });
  });
}
