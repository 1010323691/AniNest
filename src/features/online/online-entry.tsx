import { useQuery } from "@tanstack/react-query";
import { Play } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useIsOnlineMode } from "@/hooks/useWatchMode";
import { formatDuration } from "@/lib/format";
import { cn } from "@/lib/utils";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { PlayCatalog } from "@/types/online";
import { episodeLabel } from "./online-store";
import { usePlayEpisode } from "./use-play-episode";

/** 详情页在线追番入口：番剧播放目录、按集号在线播放、继续观看。资源库模式返回 undefined */
export function useOnlineEpisodes(animeId: number, animeTitle: string) {
  const online = useIsOnlineMode();
  const catalog = useQuery<PlayCatalog>({
    queryKey: queryKeys.playCatalog(animeId),
    queryFn: () => ipc.getPlayCatalog(animeId),
    enabled: online,
    staleTime: 30_000,
  }).data;
  const play = usePlayEpisode();
  if (!online) return undefined;
  const main = catalog?.episodes.filter((e) => e.kind === "ep") ?? [];
  const watched = new Set(main.filter((e) => e.progress?.finished).map((e) => e.number));
  const resume = catalog?.resumeKey ? (catalog.episodes.find((e) => e.key === catalog.resumeKey) ?? null) : null;
  return {
    catalog,
    watched,
    resume,
    pending: play.isPending,
    /** 正片第 n 集（统一入口：本地优先，没有时选源） */
    play: (n: number, title: string) => play.mutate({ animeId, episodeKey: `ep:${n}`, animeTitle, episodeTitle: title || undefined }),
    playKey: (key: string, title: string) => play.mutate({ animeId, episodeKey: key, animeTitle, episodeTitle: title || undefined }),
  };
}

export type OnlineEpisodes = NonNullable<ReturnType<typeof useOnlineEpisodes>>;

/** 在线模式的主按钮：继续 / 播放共享进度里的下一集（本地有文件时同样走本地） */
export function OnlineResumeButton({ online, className, compact }: { online: OnlineEpisodes; className?: string; compact?: boolean }) {
  const { t } = useTranslation();
  const target = online.resume ?? online.catalog?.episodes.find((e) => e.aired && e.kind === "ep") ?? null;
  if (!target) return null;
  const pos = target.progress && !target.progress.finished ? target.progress.position : 0;
  const label = episodeLabel(target.key, t);
  return (
    <Button size="lg" variant="primary" className={cn(compact && "h-11 min-w-0 gap-1.5 rounded-full px-3.5 text-[15px]", className)} disabled={online.pending} onClick={() => online.playKey(target.key, target.title)}>
      <Play className="fill-current" />
      <span className="truncate">{pos > 5 ? `${t("online.continueOnline", { label })} · ${formatDuration(pos)}` : `${t("online.playOnline")} ${label}`}</span>
    </Button>
  );
}
