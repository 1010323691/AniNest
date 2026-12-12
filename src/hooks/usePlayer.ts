import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { needsMpv } from "@/features/library/player-route";
import { beginSelection, useWebPlayer } from "@/features/library/player-state";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { isAndroid, isRemoteBackend } from "@/services/runtime";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { MediaFile } from "@/types/library";

export interface PlayerState {
  /** 能不能播放：播放页三端都能用，所以总是 true；桌面版要用 mpv 的文件另看 mpvAvailable */
  available: boolean;
  /** 桌面版找没找到 mpv（网页版没有 mpv，视为 false） */
  mpvAvailable: boolean;
  playingMediaId: number | null;
}

/** 播放器事件由应用根部的 useSubscriptionEvents 统一处理 */
export function usePlayerState(): { data: PlayerState | undefined } {
  const webFile = useWebPlayer((s) => s.source?.kind === "library" ? s.source.file : null);
  const remote = isRemoteBackend() || isAndroid;
  const mpv = useQuery({ queryKey: ["player"], queryFn: ipc.getPlayerState, staleTime: 5_000, enabled: !remote });
  if (remote) return { data: { available: true, mpvAvailable: false, playingMediaId: webFile?.id ?? null } };
  if (!mpv.data) return { data: undefined };
  return { data: { available: true, mpvAvailable: mpv.data.available, playingMediaId: webFile?.id ?? mpv.data.playingMediaId } };
}

export function usePlay() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  return useMutation<void, AppError, MediaFile>({
    mutationFn: async (f) => {
      const active = beginSelection();
      const remote = isRemoteBackend();
      // 设置可能还没读到（刚启动就点播放）：先取到再分流，免得开着超分却进了播放页
      const settings = remote ? undefined : await qc.ensureQueryData({ queryKey: queryKeys.settings, queryFn: ipc.getSettings });
      if (!active()) return;
      if (needsMpv(f, settings?.player)) {
        await ipc.playMedia(f.id);
        if (active()) useWebPlayer.getState().open(null);
        return;
      }
      let file = f;
      if (!remote) {
        // 换到播放页时关掉 mpv，免得两边同时出声。mpv 正播着这一集时，它关闭时才写入断点：重新读一次，从那里接着播
        const playing = qc.getQueryData<{ playingMediaId: number | null }>(["player"])?.playingMediaId === f.id;
        await ipc.stopPlayer().catch(() => {});
        if (playing) file = (await ipc.listLibraryFiles(f.animeId, f.title).catch(() => [])).find((x) => x.id === f.id) ?? f;
      }
      if (active()) useWebPlayer.getState().open({ kind: "library", file });
    },
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["player"] }),
    onError: (e) => toast.error(t("player.failed"), e.message),
  });
}
