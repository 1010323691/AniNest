import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AlertDialog } from "radix-ui";
import { Archive, ArchiveRestore, ChevronDown, ChevronLeft, Pause, Play, RefreshCw, Star, Trash2 } from "lucide-react";
import { useNavigate, useParams } from "react-router";
import { useTranslation } from "react-i18next";
import { Cover, CoverBackdrop } from "@/components/anime/cover";
import { FollowButton } from "@/components/anime/follow-button";
import { ErrorState } from "@/components/feedback/error-state";
import { Button } from "@/components/ui/button";
import { Menu, MenuItem, MenuSeparator } from "@/components/ui/menu";
import { Skeleton } from "@/components/ui/skeleton";
import { useRefreshSubscription, useUnsubscribe, useUpdateSubscription } from "@/hooks/useSubscriptions";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { AppError } from "@/types/app";
import { displayName, isCompleted, type AnimeDetail } from "@/types/anime";
import { nextEpisode } from "@/lib/airing";
import { cn } from "@/lib/utils";
import { FileList, ManageToggle, OtherFiles, PlayButton, PlayerNotice, useLibraryPlayback, useManaging } from "@/features/library/episodes";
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
  const toggle = <ManageToggle pb={pb} managing={managing} onManage={toggleManaging} />;
  return (
    <div className="mt-8 flex flex-col gap-6">
      <div>
        <PlayButton pb={pb} />
        <PlayerNotice pb={pb} />
      </div>
      {managing ? <FileList files={pb.list} action={toggle} /> : <OtherFiles title={t("anime.episodes")} files={pb.list} pb={pb} action={toggle} />}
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
  const toggle = <ManageToggle pb={pb} managing={managing} onManage={toggleManaging} />;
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

          {/* 操作区最多两个按钮：一个主按钮（有文件时播放，否则追番），加一个追番状态按钮；其余操作收进它的菜单 */}
          <div className="mt-6 flex flex-wrap items-center gap-2">
            <PlayButton pb={pb} />
            {sub ? <SubscriptionMenu anime={anime} /> : <FollowButton anime={anime} followed={false} size="lg" variant={pb.list.length ? "outline" : "primary"} className={pb.list.length ? "bg-surface/70 backdrop-blur-sm" : undefined} />}
          </div>
          <PlayerNotice pb={pb} />

          {anime.summary && <Summary text={anime.summary} />}
        </div>
      </section>

      {managing ? (
        <FileList files={pb.list} action={toggle} />
      ) : (
        <EpisodeGrid episodes={anime.episodes} found={sub?.selectedEpisodes ?? []} next={next?.n} pb={pb} action={toggle} />
      )}
      {sub && <SubscriptionPanel subscription={sub} />}
    </div>
  );
}

/**
 * 追番状态按钮：标签就是当前状态（追番中 / 已暂停 / 已归档），点开是追番相关的全部操作。
 * 取消追番会删除文件，放在菜单最下面、用危险色，并且仍要二次确认
 */
function SubscriptionMenu({ anime }: { anime: AnimeDetail }) {
  const { t } = useTranslation();
  const sub = anime.subscription!;
  const update = useUpdateSubscription();
  const refresh = useRefreshSubscription();
  const unsubscribe = useUnsubscribe();
  const [confirming, setConfirming] = useState(false);
  const paused = sub.status === "paused";
  const archived = sub.archivedAt != null;
  const label = archived ? t("follow.archived") : paused ? t("follow.paused") : t("follow.following");

  return (
    <>
      <Menu
        trigger={
          <Button size="lg" variant="outline" className="bg-surface/70 backdrop-blur-sm" aria-label={label}>
            {archived ? (
              <Archive className="text-fg-muted" />
            ) : (
              <span aria-hidden className={cn("size-2 rounded-full", paused ? "bg-fg-subtle" : "animate-pulse bg-accent")} />
            )}
            {label}
            {refresh.isPending ? <RefreshCw className="animate-spin text-fg-muted" /> : <ChevronDown className="text-fg-muted" />}
          </Button>
        }
      >
        <MenuItem disabled={refresh.isPending} onSelect={() => refresh.mutate(sub)}>
          <RefreshCw />
          {t("follow.refresh")}
        </MenuItem>
        {!archived && (
          <MenuItem disabled={update.isPending} onSelect={() => update.mutate({ id: sub.id, patch: { status: paused ? "active" : "paused" } })}>
            {paused ? <Play /> : <Pause />}
            {paused ? t("follow.resume") : t("follow.pause")}
          </MenuItem>
        )}
        {/* 归档只对已完结的番显示入口；已归档的随时可以取消 */}
        {(archived || isCompleted(anime)) && (
          <MenuItem disabled={update.isPending} onSelect={() => update.mutate({ id: sub.id, patch: { archived: !archived } })}>
            {archived ? <ArchiveRestore /> : <Archive />}
            {archived ? t("follow.unarchive") : t("follow.archive")}
          </MenuItem>
        )}
        <MenuSeparator />
        <MenuItem danger onSelect={() => setConfirming(true)}>
          <Trash2 />
          {t("follow.unfollow")}…
        </MenuItem>
      </Menu>
      <UnfollowDialog name={displayName(anime)} open={confirming} onOpenChange={setConfirming} onConfirm={() => unsubscribe.mutate(sub)} />
    </>
  );
}

/** 取消追番：同时删除下载任务、已下载的文件和媒体库里的番剧目录 */
function UnfollowDialog({ name, open, onOpenChange, onConfirm }: { name: string; open: boolean; onOpenChange: (v: boolean) => void; onConfirm: () => void }) {
  const { t } = useTranslation();
  return (
    <AlertDialog.Root open={open} onOpenChange={onOpenChange}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <AlertDialog.Content className="fixed top-1/2 left-1/2 z-50 w-[min(440px,90vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop">
          <AlertDialog.Title className="text-base font-semibold">{t("follow.unfollowConfirmTitle", { name })}</AlertDialog.Title>
          <AlertDialog.Description className="mt-2 text-[13px] text-fg-muted">
            {t("follow.unfollowDeleteDesc")}
          </AlertDialog.Description>
          <div className="mt-6 flex justify-end gap-2">
            <AlertDialog.Cancel asChild>
              <Button variant="ghost">{t("common.cancel")}</Button>
            </AlertDialog.Cancel>
            <AlertDialog.Action asChild>
              <Button variant="danger" onClick={onConfirm}>
                {t("follow.unfollowConfirm")}
              </Button>
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
