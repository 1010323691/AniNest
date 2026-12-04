import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { useWebPlayer } from "@/features/library/web-player";
import { ipc } from "@/services/ipc";
import { isWeb } from "@/services/runtime";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { MediaFile } from "@/types/library";

export interface PlayerState {
  available: boolean;
  playingMediaId: number | null;
}

/** 播放器事件由应用根部的 useSubscriptionEvents 统一处理 */
export function usePlayerState() {
  const webFile = useWebPlayer((s) => s.file);
  const desktop = useQuery<PlayerState>({ queryKey: ["player"], queryFn: ipc.getPlayerState, staleTime: 5_000, enabled: !isWeb });
  // 网页版总能用浏览器播放
  if (isWeb) return { data: { available: true, playingMediaId: webFile?.id ?? null } as PlayerState };
  return desktop;
}

export function usePlay() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  return useMutation<void, AppError, MediaFile>({
    mutationFn: async (f) => {
      if (isWeb) useWebPlayer.setState({ file: f });
      else await ipc.playMedia(f.id);
    },
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["player"] }),
    onError: (e) => toast.error(t("player.failed"), e.message),
  });
}
