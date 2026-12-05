import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { AlertDialog } from "radix-ui";
import { Archive, ArchiveRestore, ChevronLeft, Pause, Play, RefreshCw, Star, Trash2 } from "lucide-react";
import { useNavigate, useParams } from "react-router";
import { useTranslation } from "react-i18next";
import { Cover, CoverBackdrop } from "@/components/anime/cover";
import { FollowButton } from "@/components/anime/follow-button";
import { ErrorState } from "@/components/feedback/error-state";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useRefreshSubscription, useUnsubscribe, useUpdateSubscription } from "@/hooks/useSubscriptions";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { AppError } from "@/types/app";
import { displayName, isCompleted, type AnimeDetail } from "@/types/anime";
import { nextEpisode } from "@/lib/airing";
import { cn } from "@/lib/utils";
import { FileList, OtherFiles, PlaybackActions, useLibraryPlayback, useManaging } from "@/features/library/episodes";
import { EpisodeGrid } from "./episode-grid";
import { SubscriptionPanel } from "./subscription-panel";
import { Summary } from "./summary";

export function AnimePage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const id = Number(useParams().id);
  const query = useQuery<AnimeDetail, AppError>({ queryKey: queryKeys.anime(id), queryFn: () => ipc.getAnime(id), enabled: Number.isInteger(id) && id > 0 });

  return (
    <div className="relative h-full overflow-y-auto">
      <div className="mx-auto w-full max-w-[1400px] px-8 pt-1 pb-12">
        <Button variant="ghost" size="sm" className="-ml-2 mb-3" onClick={() => navigate(-1)}>
          <ChevronLeft />
          {t("common.back")}
        </Button>
        {query.isPending ? (
          <DetailSkeleton />
        ) : query.isError ? (
          <>
            <ErrorState title={t("anime.loadFailed")} message={query.error.message} onRetry={() => void query.refetch()} />
            <LocalFallback animeId={id} />
          </>
        ) : (
          <Detail anime={query.data} />
        )}
      </div>
    </div>
  );
}

/** 番剧信息读不到（离线且没有缓存）时，媒体库里已有的集照样能播 */
function LocalFallback({ animeId }: { animeId: number }) {
  const { t } = useTranslation();
  const pb = useLibraryPlayback(animeId, "");
  const [managing, toggleManaging] = useManaging(pb);
  if (!pb.list.length) return null;
  return (
    <div className="mt-8 flex flex-col gap-6">
      <div className="flex flex-wrap items-center gap-2">
        <PlaybackActions pb={pb} managing={managing} onManage={toggleManaging} />
      </div>
      {managing ? <FileList files={pb.list} /> : <OtherFiles title={t("anime.episodes")} files={pb.list} pb={pb} />}
    </div>
  );
}

function DetailSkeleton() {
  return (
    <div className="flex gap-8">
      <Skeleton className="aspect-[2/3] w-52 shrink-0 rounded-xl" />
      <div className="flex flex-1 flex-col gap-3 pt-2">
        <Skeleton className="h-8 w-2/3" />
        <Skeleton className="h-4 w-1/3" />
        <Skeleton className="mt-4 h-4 w-full" />
        <Skeleton className="h-4 w-full" />
        <Skeleton className="h-4 w-3/4" />
      </div>
    </div>
  );
}

function Detail({ anime }: { anime: AnimeDetail }) {
  const { t } = useTranslation();
  const sub = anime.subscription;
  const title = displayName(anime);
  const next = nextEpisode(anime);
  // 媒体库里已有的集：剧集格子可直接点击播放
  const pb = useLibraryPlayback(anime.id, title);
  const [managing, toggleManaging] = useManaging(pb);
  const meta = [
    anime.airDate && t("anime.airDate", { date: anime.airDate }),
    anime.eps && t("anime.eps", { count: anime.eps }),
    anime.platform,
    next && t("anime.nextEpisode", { n: next.n, weekday: t(`schedule.weekday.${next.weekday}` as "schedule.weekday.1"), time: next.time }),
  ].filter(Boolean);

  return (
    <div className="flex animate-fade-in flex-col gap-10">
      {/* 封面虚化背景 */}
      {anime.cover && (
        <div aria-hidden className="pointer-events-none absolute inset-x-0 top-0 h-[420px] overflow-hidden">
          <CoverBackdrop src={anime.cover} />
          <div className="absolute inset-0 bg-gradient-to-b from-transparent to-bg" />
        </div>
      )}

      <section className="relative flex gap-8">
        <Cover src={anime.cover} alt={title} className="aspect-[2/3] w-52 shrink-0 rounded-xl shadow-pop ring-1 ring-border" />
        <div className="flex min-w-0 flex-1 flex-col pt-1">
          <h1 data-selectable className="text-[28px] leading-tight font-semibold tracking-tight">
            {title}
          </h1>
          {anime.nameCn && anime.name !== anime.nameCn && (
            <p data-selectable className="mt-1.5 text-[14px] text-fg-muted">
              {anime.name}
            </p>
          )}
          <div className="mt-4 flex flex-wrap items-center gap-x-4 gap-y-2 text-[13px] text-fg-muted">
            {anime.score != null && (
              <span className="flex items-center gap-1 font-semibold text-fg">
                <Star className="size-4 fill-amber-400 text-amber-400" />
                {anime.score.toFixed(1)}
                {anime.rank != null && <span className="ml-1 font-normal text-fg-subtle">#{anime.rank}</span>}
              </span>
            )}
            {meta.map((m) => (
              <span key={m}>{m}</span>
            ))}
          </div>
          {anime.tags.length > 0 && (
            <div className="mt-4 flex flex-wrap gap-1.5">
              {anime.tags.slice(0, 8).map((tag) => (
                <span key={tag} className="rounded-md bg-surface-3 px-2 py-0.5 text-xs text-fg-muted">
                  {tag}
                </span>
              ))}
            </div>
          )}

          <div className="mt-6 flex flex-wrap items-center gap-2">
            <PlaybackActions pb={pb} managing={managing} onManage={toggleManaging} />
            {sub ? <SubscriptionActions anime={anime} /> : <FollowButton anime={anime} followed={false} size="lg" />}
          </div>

          {anime.summary && <Summary text={anime.summary} />}
        </div>
      </section>

      {managing ? (
        <FileList files={pb.list} />
      ) : (
        <EpisodeGrid episodes={anime.episodes} found={sub?.selectedEpisodes ?? []} next={next?.n} pb={pb} />
      )}
      {sub && <SubscriptionPanel subscription={sub} />}
    </div>
  );
}

function SubscriptionActions({ anime }: { anime: AnimeDetail }) {
  const { t } = useTranslation();
  const sub = anime.subscription!;
  const update = useUpdateSubscription();
  const refresh = useRefreshSubscription();
  const unsubscribe = useUnsubscribe();
  const paused = sub.status === "paused";
  const archived = sub.archivedAt != null;

  return (
    <>
      <span className={cn("flex h-11 items-center gap-2 rounded-md px-4 text-[14px] font-medium", paused ? "bg-surface-3 text-fg-muted" : "bg-accent-soft text-accent")}>
        <span className={cn("size-2 rounded-full", paused ? "bg-fg-subtle" : "animate-pulse bg-accent")} />
        {archived ? t("follow.archived") : paused ? t("follow.paused") : t("follow.following")}
      </span>
      <Button size="lg" variant="outline" disabled={refresh.isPending} onClick={() => refresh.mutate(sub)}>
        <RefreshCw className={cn(refresh.isPending && "animate-spin")} />
        {t("follow.refresh")}
      </Button>
      {!archived && (
        <Button size="lg" variant="ghost" disabled={update.isPending} onClick={() => update.mutate({ id: sub.id, patch: { status: paused ? "active" : "paused" } })}>
          {paused ? <Play /> : <Pause />}
          {paused ? t("follow.resume") : t("follow.pause")}
        </Button>
      )}
      {/* 归档只对已完结的番显示入口；已归档的随时可以取消 */}
      {(archived || isCompleted(anime)) && (
        <Button size="lg" variant="ghost" disabled={update.isPending} onClick={() => update.mutate({ id: sub.id, patch: { archived: !archived } })}>
          {archived ? <ArchiveRestore /> : <Archive />}
          {archived ? t("follow.unarchive") : t("follow.archive")}
        </Button>
      )}
      <UnfollowDialog
        name={displayName(anime)}
        onConfirm={(deleteFiles) => unsubscribe.mutate({ sub, deleteFiles })}
        trigger={
          <Button size="lg" variant="ghost" className="text-fg-subtle hover:text-danger">
            <Trash2 />
            {t("follow.unfollow")}
          </Button>
        }
      />
    </>
  );
}

/** 取消追番：默认保留已下载的文件，勾选后才一并删除 */
function UnfollowDialog({ name, trigger, onConfirm }: { name: string; trigger: ReactNode; onConfirm: (deleteFiles: boolean) => void }) {
  const { t } = useTranslation();
  const [deleteFiles, setDeleteFiles] = useState(false);
  return (
    <AlertDialog.Root onOpenChange={(o) => o && setDeleteFiles(false)}>
      <AlertDialog.Trigger asChild>{trigger}</AlertDialog.Trigger>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <AlertDialog.Content className="fixed top-1/2 left-1/2 z-50 w-[min(440px,90vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop">
          <AlertDialog.Title className="text-base font-semibold">{t("follow.unfollowConfirmTitle", { name })}</AlertDialog.Title>
          <AlertDialog.Description className="mt-2 text-[13px] text-fg-muted">
            {deleteFiles ? t("follow.unfollowDeleteDesc") : t("follow.unfollowKeepDesc")}
          </AlertDialog.Description>
          <label className="mt-4 flex cursor-pointer items-center gap-2.5 text-[13px]">
            <input type="checkbox" checked={deleteFiles} onChange={(e) => setDeleteFiles(e.target.checked)} className="size-4 accent-[var(--danger)]" />
            {t("follow.unfollowDeleteFiles")}
          </label>
          <div className="mt-6 flex justify-end gap-2">
            <AlertDialog.Cancel asChild>
              <Button variant="ghost">{t("common.cancel")}</Button>
            </AlertDialog.Cancel>
            <AlertDialog.Action asChild>
              <Button variant="danger" onClick={() => onConfirm(deleteFiles)}>
                {deleteFiles ? t("follow.unfollowConfirm") : t("follow.unfollow")}
              </Button>
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
