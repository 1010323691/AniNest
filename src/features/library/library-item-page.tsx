import { useQuery } from "@tanstack/react-query";
import { ChevronLeft } from "lucide-react";
import { Navigate, useNavigate, useSearchParams } from "react-router";
import { useTranslation } from "react-i18next";
import { Cover, CoverBackdrop } from "@/components/anime/cover";
import { ErrorState } from "@/components/feedback/error-state";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { formatBytes } from "@/lib/format";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { AppError } from "@/types/app";
import type { LibraryEntry } from "@/types/library";
import { MatchDialog } from "./match-dialog";
import { EpisodeTile, FileList, ManageToggle, OtherFiles, PlayButton, PlayerNotice, SectionHead, fileDetail, useLibraryPlayback, useManaging } from "./episodes";

/**
 * 没有对应 Bangumi 条目的本地番剧（导入或扫描进来、未识别出番剧）。
 * 有条目的番剧统一在番剧详情页播放，旧链接转过去。
 */
export function LibraryItemPage() {
  const [params] = useSearchParams();
  const anime = params.get("anime");
  if (anime) return <Navigate replace to={`/anime/${anime}`} />;
  return <LocalAnime title={params.get("title") ?? ""} />;
}

function LocalAnime({ title }: { title: string }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const pb = useLibraryPlayback(null, title);
  const library = useQuery<LibraryEntry[], AppError>({ queryKey: queryKeys.library, queryFn: ipc.listLibrary });
  const cover = library.data?.find((e) => e.animeId == null && e.title === title)?.cover ?? null;
  const [managing, toggleManaging] = useManaging(pb);
  const toggle = <ManageToggle pb={pb} managing={managing} onManage={toggleManaging} />;

  const files = pb.list;
  const numbered = files.filter((f) => f.episode != null);
  const others = files.filter((f) => f.episode == null);
  const watched = files.filter((f) => f.finished).length;
  const meta = [
    t("library.episodes", { count: files.length }),
    files.length > 0 && formatBytes(files.reduce((s, f) => s + f.size, 0)),
    watched > 0 && t("library.watchedCount", { watched, total: files.length }),
  ].filter(Boolean) as string[];

  return (
    <div className="relative h-full overflow-y-auto">
      {cover && (
        <div aria-hidden className="pointer-events-none absolute inset-x-0 top-0 h-[420px] overflow-hidden">
          <CoverBackdrop src={cover} />
          <div className="absolute inset-0 bg-gradient-to-b from-transparent to-bg" />
        </div>
      )}
      <div className="relative mx-auto w-full max-w-[1400px] px-8 pt-1 pb-12">
        <Button variant="ghost" size="sm" className="-ml-2 mb-3" onClick={() => navigate(-1)}>
          <ChevronLeft />
          {t("common.back")}
        </Button>

        <div className="flex animate-fade-in flex-col gap-10">
          <section className="flex gap-8">
            <Cover src={cover} alt={title} className="aspect-[2/3] w-52 shrink-0 rounded-xl shadow-pop ring-1 ring-border" />
            <div className="flex min-w-0 flex-1 flex-col pt-1">
              <h1 data-selectable className="text-[28px] leading-tight font-semibold tracking-tight">
                {title}
              </h1>
              <div className="mt-4 flex flex-wrap items-center gap-x-4 gap-y-2 text-[13px] text-fg-muted">
                {meta.map((m) => (
                  <span key={m}>{m}</span>
                ))}
              </div>
              {/* 与番剧详情页一致：一个主按钮（播放），加一个次要按钮（匹配番剧） */}
              <div className="mt-6 flex flex-wrap items-center gap-2">
                <PlayButton pb={pb} />
                <MatchDialog title={title} />
              </div>
              <p className="mt-3 text-[13px] text-fg-subtle">{t("library.matchHint")}</p>
              <PlayerNotice pb={pb} />
            </div>
          </section>

          {pb.files.isPending ? (
            <div className="grid grid-cols-[repeat(auto-fill,minmax(56px,1fr))] gap-2">
              {Array.from({ length: 12 }, (_, i) => (
                <Skeleton key={i} className="h-11 rounded-md" />
              ))}
            </div>
          ) : pb.files.isError ? (
            <ErrorState message={pb.files.error.message} onRetry={() => void pb.files.refetch()} />
          ) : managing ? (
            <FileList files={files} action={toggle} />
          ) : (
            <>
              {numbered.length > 0 && (
                <section>
                  <SectionHead title={t("anime.episodes")} action={toggle} />
                  <div className="grid grid-cols-[repeat(auto-fill,minmax(56px,1fr))] gap-2">
                    {numbered.map((f) => (
                      <EpisodeTile
                        key={f.id}
                        label={f.episode}
                        tooltip={
                          <span className="block max-w-96 break-all">
                            {t("anime.episodeN", { n: f.episode })} · {fileDetail(f, t)}
                          </span>
                        }
                        file={f}
                        playing={pb.playingId === f.id}
                        isNext={pb.next?.id === f.id}
                        canPlay={pb.canPlay}
                        onPlay={pb.play}
                      />
                    ))}
                  </div>
                </section>
              )}
              <OtherFiles title={numbered.length ? t("library.otherFiles") : t("anime.episodes")} files={others} pb={pb} action={numbered.length ? undefined : toggle} />
            </>
          )}
        </div>
      </div>
    </div>
  );
}
