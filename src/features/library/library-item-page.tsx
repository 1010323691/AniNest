import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ChevronLeft } from "lucide-react";
import { Navigate, useNavigate, useSearchParams } from "react-router";
import { useTranslation } from "react-i18next";
import { Cover, CoverBackdrop } from "@/components/anime/cover";
import { ErrorState } from "@/components/feedback/error-state";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { formatBytes } from "@/lib/format";
import { useIsMobile, useIsTouch } from "@/hooks/useMedia";
import { cn } from "@/lib/utils";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { AppError } from "@/types/app";
import type { LibraryEntry } from "@/types/library";
import { MatchDialog } from "./match-dialog";
import { EpisodeSheet, EpisodeTile, FileList, ManageToggle, OtherFiles, PlayButton, PlayerNotice, SectionHead, fileDetail, fileName, useLibraryPlayback, useManaging } from "./episodes";
import { EpisodeCard, EpisodeStrip } from "@/components/mobile/episode-card";
import { Block, BlockHead, Cell, EpisodesSheet, MobileActionCard, MobileHero, MobileHeroPage, MobilePlayButton } from "@/features/anime/mobile-detail";
import type { MediaFile } from "@/types/library";

/**
 * 没有对应 Bangumi 条目的本地番剧（导入或扫描进来、未识别出番剧）。
 * 有条目的番剧统一在番剧详情页播放，旧链接转过去。
 */
export function LibraryItemPage() {
  const [params] = useSearchParams();
  const anime = params.get("anime");
  const mobile = useIsMobile();
  if (anime) return <Navigate replace to={`/anime/${anime}`} />;
  // 手机：与番剧详情同一套头图 + 主操作卡 + 横滑选集
  return mobile ? <MobileLocalAnime title={params.get("title") ?? ""} /> : <LocalAnime title={params.get("title") ?? ""} />;
}

function MobileLocalAnime({ title }: { title: string }) {
  const { t } = useTranslation();
  const pb = useLibraryPlayback(null, title);
  const library = useQuery<LibraryEntry[], AppError>({ queryKey: queryKeys.library, queryFn: ipc.listLibrary });
  const cover = library.data?.find((e) => e.animeId == null && e.title === title)?.cover ?? null;
  const [managing, toggleManaging] = useManaging(pb);
  const [sheet, setSheet] = useState(false);
  const [detail, setDetail] = useState<number | null>(null);
  const files = pb.list;
  const numbered = files.filter((f) => f.episode != null).sort((a, b) => (a.episode ?? 0) - (b.episode ?? 0));
  const others = files.filter((f) => f.episode == null);
  const detailFile = numbered.find((f) => f.id === detail);
  const watched = files.filter((f) => f.finished).length;
  const current = files.find((f) => f.id === pb.playingId) ?? pb.next;
  const meta = [
    t("library.episodes", { count: files.length }),
    files.length > 0 && formatBytes(files.reduce((s, f) => s + f.size, 0)),
    watched > 0 && t("library.watchedCount", { watched, total: files.length }),
  ].filter(Boolean) as string[];
  const toggle = <ManageToggle pb={pb} managing={managing} onManage={toggleManaging} />;
  const tap = (f: MediaFile) => {
    if (!f.missing && pb.canPlay) {
      setSheet(false);
      pb.play(f);
    } else setDetail(f.id);
  };
  const card = (f: MediaFile) => {
    const playing = f.id === current?.id;
    return (
      <EpisodeCard
        key={f.id}
        n={f.episode ?? 0}
        title={fileName(f)}
        badge={f.missing ? "missing" : "downloaded"}
        watched={!!f.finished}
        playing={playing}
        progress={playing && f.duration ? (f.position ?? 0) / f.duration : undefined}
        dim={f.missing}
        onClick={() => tap(f)}
      />
    );
  };

  return (
    <MobileHeroPage
      title={title}
      cover={cover}
      hero={
        <MobileHero cover={cover} title={title}>
          <h1 data-selectable className="line-clamp-3 text-xl leading-tight font-bold break-all">
            {title}
          </h1>
          <p className="text-[12.5px] opacity-90">{meta.join(" · ")}</p>
        </MobileHero>
      }
    >
      <MobileActionCard>
        <div className="flex gap-2.5">
          {pb.list.length > 0 && <MobilePlayButton pb={pb} className="flex-[1.4]" />}
          <MatchDialog
            title={title}
            trigger={
              <Button variant="secondary" size="lg" className="h-11 min-w-0 flex-1 rounded-full text-[15px]">
                {t("library.match")}
              </Button>
            }
          />
        </div>
        <p className="text-[13px] leading-relaxed text-fg-muted">{t("library.matchHint")}</p>
      </MobileActionCard>

      <div className="flex flex-col gap-2.5 px-3 pt-2.5 pb-[calc(1.5rem+env(safe-area-inset-bottom))]">
        <PlayerNotice pb={pb} />
        {pb.files.isPending ? (
          <Block>
            <Skeleton className="h-[62px] rounded-lg" />
          </Block>
        ) : pb.files.isError ? (
          <ErrorState message={pb.files.error.message} onRetry={() => void pb.files.refetch()} />
        ) : managing ? (
          <Block>
            <FileList files={files} action={toggle} />
          </Block>
        ) : (
          <>
            {numbered.length > 0 && (
              <Block>
                <BlockHead title={t("player.episodes")} note={t("library.episodes", { count: numbered.length })} onClick={() => setSheet(true)} />
                <EpisodeStrip>{numbered.map(card)}</EpisodeStrip>
              </Block>
            )}
            {others.length > 0 && (
              <Block>
                <OtherFiles title={numbered.length ? t("library.otherFiles") : t("anime.episodes")} files={others} pb={pb} />
              </Block>
            )}
            {files.length > 0 && (
              <Block className="overflow-hidden p-0">
                <Cell label={t("anime.files")} value={meta.slice(0, 2).join(" · ")} onClick={toggleManaging} />
              </Block>
            )}
          </>
        )}
      </div>

      {numbered.length > 0 && (
        <EpisodesSheet open={sheet} onOpenChange={setSheet} count={numbered.length} renderCard={(i) => card(numbered[i]!)} onManage={() => (setSheet(false), !managing && toggleManaging())} />
      )}
      <EpisodeSheet
        open={!!detailFile}
        onOpenChange={(v) => !v && setDetail(null)}
        title={detailFile ? t("anime.episodeN", { n: detailFile.episode }) : ""}
        found
        file={detailFile}
        pb={pb}
      />
    </MobileHeroPage>
  );
}

function LocalAnime({ title }: { title: string }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const mobile = useIsMobile();
  const pb = useLibraryPlayback(null, title);
  const library = useQuery<LibraryEntry[], AppError>({ queryKey: queryKeys.library, queryFn: ipc.listLibrary });
  const cover = library.data?.find((e) => e.animeId == null && e.title === title)?.cover ?? null;
  const [managing, toggleManaging] = useManaging(pb);
  const toggle = <ManageToggle pb={pb} managing={managing} onManage={toggleManaging} />;

  const files = pb.list;
  const numbered = files.filter((f) => f.episode != null);
  const others = files.filter((f) => f.episode == null);
  // 触屏上点剧集格子先打开单集抽屉（文件信息、播放、标记已看、删除），代替悬停提示
  const touch = useIsTouch();
  const [detail, setDetail] = useState<number | null>(null);
  const detailFile = numbered.find((f) => f.id === detail);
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
      {mobile && (
        // 手机：返回顶栏（吸顶），标题居中截断
        <div className="sticky top-0 z-10 flex h-12 items-center gap-1 bg-bg/90 px-1 backdrop-blur-xl">
          <button type="button" aria-label={t("common.back")} onClick={() => navigate(-1)} className="flex size-11 shrink-0 items-center justify-center rounded-full active:bg-surface-3">
            <ChevronLeft className="size-6" />
          </button>
          <span className="min-w-0 flex-1 truncate pr-12 text-center text-[17px] font-semibold">{title}</span>
        </div>
      )}
      <div className="relative mx-auto w-full max-w-[1400px] px-8 pt-1 pb-12 mobile:px-4 mobile:pt-2 mobile:pb-[calc(6.5rem+env(safe-area-inset-bottom))]">
        {!mobile && (
          <Button variant="ghost" size="sm" className="-ml-2 mb-3" onClick={() => navigate(-1)}>
            <ChevronLeft />
            {t("common.back")}
          </Button>
        )}

        <div className="flex animate-fade-in flex-col gap-10 mobile:gap-6">
          <section className="flex gap-8 mobile:gap-4">
            <Cover src={cover} alt={title} className="aspect-[2/3] w-52 shrink-0 rounded-xl shadow-pop ring-1 ring-border mobile:w-[104px] mobile:rounded-lg mobile:shadow-card" />
            <div className="flex min-w-0 flex-1 flex-col pt-1 mobile:pt-0">
              <h1 data-selectable className="text-[28px] leading-tight font-semibold tracking-tight mobile:text-xl mobile:break-all">
                {title}
              </h1>
              <div className="mt-4 flex flex-wrap items-center gap-x-4 gap-y-2 text-[13px] text-fg-muted mobile:mt-2 mobile:gap-x-3 mobile:text-sm">
                {meta.map((m) => (
                  <span key={m}>{m}</span>
                ))}
              </div>
              {/* 与番剧详情页一致：一个主按钮（播放），加一个次要按钮（匹配番剧）。手机上挪到底部固定栏 */}
              {!mobile && (
                <div className="mt-6 flex flex-wrap items-center gap-2">
                  <PlayButton pb={pb} />
                  <MatchDialog title={title} />
                </div>
              )}
              {!mobile && <p className="mt-3 text-[13px] text-fg-subtle">{t("library.matchHint")}</p>}
              <PlayerNotice pb={pb} />
            </div>
          </section>
          {mobile && <p className="-mt-2 rounded-xl bg-surface-2 px-4 py-3 text-sm leading-relaxed text-fg-muted">{t("library.matchHint")}</p>}

          {pb.files.isPending ? (
            <div className="grid grid-cols-[repeat(auto-fill,minmax(56px,1fr))] gap-2 mobile:grid-cols-6">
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
                  <div className="grid grid-cols-[repeat(auto-fill,minmax(56px,1fr))] gap-2 mobile:grid-cols-6">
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
                        onDetail={touch ? () => setDetail(f.id) : undefined}
                      />
                    ))}
                  </div>
                  {touch && (
                    <EpisodeSheet
                      open={!!detailFile}
                      onOpenChange={(v) => !v && setDetail(null)}
                      title={detailFile ? t("anime.episodeN", { n: detailFile.episode }) : ""}
                      found
                      file={detailFile}
                      pb={pb}
                    />
                  )}
                </section>
              )}
              <OtherFiles title={numbered.length ? t("library.otherFiles") : t("anime.episodes")} files={others} pb={pb} action={numbered.length ? undefined : toggle} />
            </>
          )}
        </div>
      </div>
      {mobile && (
        // 手机：底部固定主操作栏（匹配 + 播放），让出底部安全区
        <div className="fixed inset-x-0 bottom-0 z-30 flex gap-2.5 border-t border-border bg-surface/95 px-4 pt-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] backdrop-blur-xl">
          <MatchDialog
            title={title}
            trigger={
              <Button variant="secondary" className={cn("h-12 text-base", pb.list.length ? "flex-1" : "flex-[2]")}>
                {t("library.match")}
              </Button>
            }
          />
          {pb.list.length > 0 && (
            <div className="flex flex-[1.4] [&>button]:h-12 [&>button]:w-full [&>button]:px-3 [&>button]:text-base">
              <PlayButton pb={pb} />
            </div>
          )}
        </div>
      )}
    </div>
  );
}
