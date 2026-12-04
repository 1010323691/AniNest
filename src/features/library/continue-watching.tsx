import { useQuery } from "@tanstack/react-query";
import { Play } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Cover } from "@/components/anime/cover";
import { Progress } from "@/components/ui/progress";
import { usePlay } from "@/hooks/usePlayer";
import { formatDuration } from "@/lib/format";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { LibraryEntry, MediaFile } from "@/types/library";

/** 「继续观看」：最近看到一半的剧集，一键接着播。封面取自媒体库条目 */
export function ContinueWatching({ entries }: { entries: LibraryEntry[] }) {
  const { t } = useTranslation();
  const play = usePlay();
  const { data, isError, refetch } = useQuery<MediaFile[]>({ queryKey: queryKeys.continueWatching, queryFn: ipc.continueWatching });
  if (isError && !data) {
    // 读取失败不等于「没有看到一半的」：给出提示与重试，而不是整块消失
    return (
      <section>
        <h2 className="mb-3 text-[15px] font-semibold">{t("library.continue")}</h2>
        <div role="alert" className="flex items-center gap-3 rounded-xl border border-dashed border-border-strong px-5 py-4 text-[13px] text-danger">
          <span className="flex-1">{t("library.continueFailed")}</span>
          <button className="rounded-md px-2 py-0.5 text-xs text-fg-muted hover:bg-surface-3 hover:text-fg" onClick={() => void refetch()}>
            {t("common.retry")}
          </button>
        </div>
      </section>
    );
  }
  if (!data?.length) return null;
  const coverOf = (f: MediaFile) => entries.find((e) => (f.animeId != null ? e.animeId === f.animeId : e.title === f.title))?.cover ?? null;

  return (
    <section>
      <h2 className="mb-3 text-[15px] font-semibold">{t("library.continue")}</h2>
      <div className="grid grid-cols-[repeat(auto-fill,minmax(300px,1fr))] gap-3">
        {data.map((f) => {
          const pct = f.duration ? (f.position ?? 0) / f.duration : 0;
          const left = f.duration && f.position ? f.duration - f.position : null;
          return (
            <button
              key={f.id}
              onClick={() => play.mutate(f)}
              disabled={play.isPending}
              className="group flex items-stretch gap-3.5 rounded-xl bg-surface-2 p-2.5 pr-4 text-left shadow-card ring-1 ring-border transition-[transform,box-shadow] duration-200 ease-out hover:-translate-y-0.5 hover:shadow-pop"
            >
              <div className="relative w-14 shrink-0">
                <Cover src={coverOf(f)} alt={f.title} className="aspect-[2/3] rounded-md" />
                <span className="absolute inset-0 flex items-center justify-center rounded-md bg-black/40 opacity-0 transition-opacity group-hover:opacity-100">
                  <Play className="ml-0.5 size-5 fill-white text-white" />
                </span>
              </div>
              <div className="flex min-w-0 flex-1 flex-col justify-center gap-1">
                <span className="truncate text-[14px] font-medium" title={f.title}>
                  {f.title}
                </span>
                <span className="truncate text-xs text-fg-muted">{f.episode != null ? t("anime.episodeN", { n: f.episode }) : f.path.split(/[\\/]/).pop()}</span>
                <div className="mt-2 flex items-center gap-2.5">
                  <Progress value={pct} className="h-1 flex-1" />
                  {left != null && <span className="shrink-0 text-[11px] text-fg-subtle tabular-nums">{t("player.remaining", { time: formatDuration(left) })}</span>}
                </div>
              </div>
            </button>
          );
        })}
      </div>
    </section>
  );
}
