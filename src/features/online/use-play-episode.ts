import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { usePlay } from "@/hooks/usePlayer";
import { ipc } from "@/services/ipc";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { MediaFile } from "@/types/library";
import type { PlayTarget } from "@/types/online";
import { useWebPlayer } from "@/features/library/web-player";
import { clientId, useOnlinePlayer, useSourcePicker, type EpisodeRef } from "./online-store";

export const candidatesKey = (animeId: number, key: string, fallback?: number) => ["episode-candidates", animeId, key, fallback ?? null] as const;

/** 正式库里的一个文件（播放目标是本地时用来交给原播放链路） */
export async function localFile(animeId: number, mediaId: number): Promise<MediaFile | null> {
  const list = await ipc.listLibraryFiles(animeId, "").catch(() => [] as MediaFile[]);
  return list.find((f) => f.id === mediaId) ?? null;
}

/** 结束当前在线会话（换集、换到本地播放、关闭） */
export function closeOnlineSession() {
  const s = useOnlinePlayer.getState().session;
  if (!s) return;
  useOnlinePlayer.setState({ session: null });
  void ipc.releaseStream(s.lease.playbackId, clientId).catch(() => {});
}

/**
 * 一集的统一播放入口（详情页、选集、下一集、「我的番剧」继续）：
 * 宿主先新鲜检查正式文件，命中走原播放器；没有时在线模式打开选源面板，用户选了才开始下载
 */
export function usePlayEpisode() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const play = usePlay();
  return useMutation<void, AppError, EpisodeRef>({
    mutationFn: async (ref) => {
      const target: PlayTarget = await ipc.getEpisodeTarget(ref.animeId, ref.episodeKey, false, ref.fallbackMediaId);
      if (target.kind === "local") {
        const file = await localFile(ref.animeId, target.mediaId);
        if (file) {
          closeOnlineSession();
          play.mutate(file);
          return;
        }
      }
      if (target.kind === "libraryOnly") {
        toast.info(t("online.libraryOnly"));
        return;
      }
      if (target.kind === "candidates") qc.setQueryData(candidatesKey(ref.animeId, ref.episodeKey, ref.fallbackMediaId), target);
      useSourcePicker.setState({ target: ref });
    },
    onError: (e) => toast.error(t("online.targetFailed"), e.message),
  });
}

/** 播放页里本地文件打开时关掉在线播放，反之亦然，避免两边同时出声 */
useWebPlayer.subscribe((s, prev) => {
  if (s.file && !prev.file) closeOnlineSession();
});
