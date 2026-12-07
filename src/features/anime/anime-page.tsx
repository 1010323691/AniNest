import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AlertDialog } from "radix-ui";
import { Archive, ArchiveRestore, CalendarClock, ChevronDown, ChevronLeft, ExternalLink, MoreHorizontal, Pause, Play, RefreshCw, Star, Trash2 } from "lucide-react";
import type { ReactNode } from "react";
import { useNavigate, useParams } from "react-router";
import { useTranslation } from "react-i18next";
import { Cover, CoverBackdrop } from "@/components/anime/cover";
import { FollowButton } from "@/components/anime/follow-button";
import { ErrorState } from "@/components/feedback/error-state";
import { Button } from "@/components/ui/button";
import { subtitleLabel } from "@/components/anime/group-version-list";
import { useNow } from "@/hooks/useNow";
import { formatBytes } from "@/lib/format";
import { Menu, MenuItem, MenuSeparator } from "@/components/ui/menu";
import { Skeleton } from "@/components/ui/skeleton";
import { useRefreshSubscription, useUnsubscribe, useUpdateSubscription } from "@/hooks/useSubscriptions";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { AppError } from "@/types/app";
import { displayName, isCompleted, type AnimeDetail } from "@/types/anime";
import { nextEpisode } from "@/lib/airing";
import { cn } from "@/lib/utils";
import { useIsMobile } from "@/hooks/useMedia";
import { sheetOnMobile } from "@/lib/mobile";
import { FileList, ManageToggle, OtherFiles, PlayButton, PlayerNotice, useLibraryPlayback, useManaging } from "@/features/library/episodes";
import { EpisodeGrid } from "./episode-grid";
import { SubscriptionPanel } from "./subscription-panel";
import { Summary } from "./summary";
import { MobileDetail } from "./mobile-detail";

export function AnimePage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const id = Number(useParams().id);
  const query = useQuery<AnimeDetail, AppError>({ queryKey: queryKeys.anime(id), queryFn: () => ipc.getAnime(id), enabled: Number.isInteger(id) && id > 0 });
  const mobile = useIsMobile();

  // 手机：模糊封面头图 + 主操作卡 + 横滑选集（v2），自带滚动容器与顶栏
  if (mobile && query.data) return <MobileDetail anime={query.data} />;

  return (
    <div className="relative h-full overflow-y-auto overscroll-contain">
      {/* 手机：吸顶的返回顶栏（‹ 返回 · 标题 · 「···」），代替页内的「返回」按钮 */}
      {mobile && <MobileTopBar title={query.data ? displayName(query.data) : ""} onBack={() => navigate(-1)} actions={query.data ? <MoreMenu anime={query.data} /> : null} />}
      <div className="mx-auto w-full max-w-[1400px] px-8 pt-1 pb-12 mobile:px-4 mobile:pt-1 mobile:pb-[calc(6rem+env(safe-area-inset-bottom))]">
        {!mobile && (
          <Button variant="ghost" size="sm" className="-ml-2 mb-3" onClick={() => navigate(-1)}>
            <ChevronLeft />
            {t("common.back")}
          </Button>
        )}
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

/** 手机端二级页顶栏：返回、标题（居中截断）、右侧操作 */
function MobileTopBar({ title, onBack, actions }: { title: string; onBack: () => void; actions?: ReactNode }) {
  const { t } = useTranslation();
  return (
    <div className="sticky top-0 z-20 flex h-12 items-center gap-1 bg-bg/90 px-1 backdrop-blur-xl">
      <button aria-label={t("common.back")} onClick={onBack} className="flex size-11 shrink-0 items-center justify-center rounded-full active:bg-surface-3">
        <ChevronLeft className="size-6" />
      </button>
      <p aria-hidden className="min-w-0 flex-1 truncate text-center text-[17px] font-semibold">{title}</p>
      <div className="flex size-11 shrink-0 items-center justify-center">{actions}</div>
    </div>
  );
}

/** 手机顶栏「···」：立即检查（已追番时）与在 Bangumi 查看；追番状态相关操作在底部栏的追番按钮里 */
export function MoreMenu({ anime }: { anime: AnimeDetail }) {
  const { t } = useTranslation();
  const refresh = useRefreshSubscription();
  const sub = anime.subscription;
  return (
    <Menu
      title={displayName(anime)}
      trigger={
        <button aria-label={t("common.more")} className="flex size-11 items-center justify-center rounded-full active:bg-surface-3">
          <MoreHorizontal className="size-6" />
        </button>
      }
    >
      {sub && (
        <MenuItem disabled={refresh.isPending} onSelect={() => refresh.mutate(sub)}>
          <RefreshCw />
          {t("follow.refresh")}
        </MenuItem>
      )}
      <MenuItem onSelect={() => void ipc.openBangumi(anime.id)}>
        <ExternalLink />
        {t("player.openBangumi")}
      </MenuItem>
    </Menu>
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
    <div className="flex gap-8 mobile:gap-4">
      <Skeleton className="aspect-[2/3] w-52 shrink-0 rounded-xl mobile:w-[104px] mobile:rounded-lg" />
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
  const [settingsOpen, setSettingsOpen] = useState(false);
  const mobile = useIsMobile();
  const toggle = <ManageToggle pb={pb} managing={managing} onManage={toggleManaging} />;
  const meta = [anime.airDate && t("anime.airDate", { date: anime.airDate.replaceAll("-", ".") }), anime.eps && t("anime.eps", { count: anime.eps }), anime.platform].filter(Boolean);
  // 标签去掉与标题重复的、「2012年7月」这类开播年月（上面已经写了）
  const tags = anime.tags.filter((tag) => tag !== title && tag !== anime.name && !/^\d{4}年\d{1,2}月$/.test(tag)).slice(0, 8);
  const present = pb.list.filter((f) => !f.missing);
  const watched = pb.list.filter((f) => f.finished).length;
  const total = anime.eps ?? anime.episodes.length;
  const size = present.reduce((n, f) => n + (f.size ?? 0), 0);
  const stats = [pb.list.length > 0 && total > 0 && t("anime.watchedStat", { watched, total }), present.length > 0 && t("anime.downloadedStat", { count: present.length })].filter(Boolean).join(" · ");
  const editSettings = () => {
    setSettingsOpen(true);
    requestAnimationFrame(() => document.getElementById("subscription-settings")?.scrollIntoView({ behavior: "smooth", block: "start" }));
  };

  const extras = (
    <>
      {next && <NextUp next={next} />}
      {tags.length > 0 && (
        <div className="flex flex-wrap gap-1.5 mobile:no-scrollbar mobile:-mx-4 mobile:flex-nowrap mobile:overflow-x-auto mobile:px-4">
          {tags.map((tag) => (
            <span key={tag} className="rounded-md bg-surface-3/80 px-2.5 py-0.5 text-xs text-fg-muted mobile:shrink-0 mobile:rounded-full mobile:px-3 mobile:py-1.5 mobile:text-[13px]">
              {tag}
            </span>
          ))}
        </div>
      )}

      {/* 主按钮（有文件时播放，否则追番）、追番状态按钮（其余追番操作收在它的菜单里）、Bangumi 页面 */}
      {/* 手机上这一行移到底部固定栏，Bangumi 链接收进顶栏「···」 */}
      {!mobile && (
        <div className="mt-0.5 flex flex-wrap items-center gap-2">
          <PlayButton pb={pb} />
          {sub ? <SubscriptionMenu anime={anime} /> : <FollowButton anime={anime} followed={false} size="lg" variant={pb.list.length ? "outline" : "primary"} className={pb.list.length ? "bg-surface/70 backdrop-blur-sm" : undefined} />}
          <Button size="lg" variant="outline" className="bg-surface/70 backdrop-blur-sm" onClick={() => void ipc.openBangumi(anime.id)}>
            {t("player.openBangumi")}
            <ExternalLink className="text-fg-muted" />
          </Button>
        </div>
      )}
      <PlayerNotice pb={pb} />

      {anime.summary && <Summary text={anime.summary} />}
    </>
  );

  return (
    <div className="flex animate-fade-in flex-col gap-4">
      <section aria-label={title} className="relative overflow-hidden rounded-2xl bg-surface-2 shadow-card">
        {/* 封面虚化成卡片底色的一层光晕 */}
        {anime.cover && (
          <div aria-hidden className="pointer-events-none absolute inset-0 saturate-150">
            <CoverBackdrop src={anime.cover} />
          </div>
        )}
        <div className="relative flex flex-wrap gap-7 p-7 mobile:flex-nowrap mobile:gap-4 mobile:p-4">
          <Cover src={anime.cover} alt={title} className="aspect-[2/3] w-[196px] shrink-0 rounded-xl shadow-pop ring-1 ring-border mobile:w-[104px] mobile:self-start mobile:rounded-lg" />
          <div className="flex min-w-0 flex-[1_1_420px] flex-col gap-3 mobile:flex-1 mobile:gap-2">
            <div>
              <h1 data-selectable className="text-[30px] leading-tight font-bold tracking-tight mobile:text-xl">
                {title}
              </h1>
              {anime.nameCn && anime.name !== anime.nameCn && (
                <p data-selectable className="mt-1 text-fg-muted mobile:line-clamp-2 mobile:text-[13px]">
                  {anime.name}
                </p>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 text-[13px] text-fg-muted mobile:gap-x-2.5 mobile:gap-y-1 mobile:text-xs">
              {anime.score != null && (
                <span className="flex items-baseline gap-1">
                  <Star className="size-4 self-center fill-amber-400 text-amber-400" />
                  <b className="text-lg text-fg tabular-nums">{anime.score.toFixed(1)}</b>
                  {anime.rank != null && <span>{t("anime.rank", { n: anime.rank })}</span>}
                </span>
              )}
              {meta.map((m) => (
                <span key={m}>{m}</span>
              ))}
            </div>
            {!mobile && extras}
          </div>
        </div>
        {/* 手机：下一集、标签、简介放在封面与信息下方，占满整行 */}
        {mobile && <div className="relative flex flex-col gap-3 px-4 pb-4">{extras}</div>}
      </section>

      <div className="flex flex-wrap items-start gap-4">
        <div className="flex min-w-0 flex-[999_1_560px] flex-col gap-4">
          <section className="rounded-xl bg-surface-2 p-5 shadow-card mobile:p-4">
            {managing ? (
              <FileList files={pb.list} action={toggle} />
            ) : (
              <EpisodeGrid episodes={anime.episodes} found={sub?.selectedEpisodes ?? []} next={next?.n} pb={pb} action={toggle} stats={stats} />
            )}
          </section>
          {sub && <SubscriptionPanel subscription={sub} settingsOpen={settingsOpen} onSettingsOpenChange={setSettingsOpen} />}
        </div>
        {(sub || present.length > 0) && (
          <aside className="flex min-w-0 flex-[1_1_280px] flex-col gap-4">
            {/* 手机上侧栏排在订阅设置折叠卡正下方，摘要卡会显得重复，只在宽屏显示 */}
            {sub && !mobile && (
              <section className="rounded-xl bg-surface-2 px-5 py-4 shadow-card mobile:px-4">
                <div className="flex items-center">
                  <h2 className="text-base font-bold">{t("subscription.settings")}</h2>
                  <Button variant="ghost" size="sm" className="ml-auto text-accent mobile:-mr-2 mobile:h-11 mobile:text-sm" onClick={editSettings}>
                    {t("anime.edit")}
                  </Button>
                </div>
                <dl className="mt-2 grid grid-cols-[auto_1fr] gap-x-3 gap-y-2.5 text-[13px] mobile:text-sm">
                  <dt className="text-fg-muted">{t("anime.group")}</dt>
                  <dd className="truncate font-medium">{sub.groupName ?? t("anime.auto")}</dd>
                  <dt className="text-fg-muted">{t("anime.resolution")}</dt>
                  <dd className="font-medium">{sub.resolution ?? t("anime.followGlobal")}</dd>
                  <dt className="text-fg-muted">{t("anime.subtitle")}</dt>
                  <dd className="font-medium">{(sub.subtitle && subtitleLabel(t, sub.subtitle, null)) ?? t("anime.followGlobal")}</dd>
                </dl>
              </section>
            )}
            <section className="flex flex-col gap-2.5 rounded-xl bg-surface-2 px-5 py-4 shadow-card mobile:px-4">
              <h2 className="text-base font-bold">{t("anime.files")}</h2>
              {present.length > 0 ? (
                <p className="text-[13px] text-fg-muted">
                  <b className="text-[15px] text-fg tabular-nums">{present.length}</b> {t("anime.filesStat", { size: formatBytes(size) })}
                </p>
              ) : (
                <p className="text-[13px] text-fg-subtle">{t("anime.noFiles")}</p>
              )}
              {pb.list.length > 0 && <div className="-ml-2">{toggle}</div>}
            </section>
          </aside>
        )}
      </div>

      {/* 手机：底部固定主操作栏（播放 / 继续第 N 集 + 追番或追番状态），拇指可达，让出底部安全区 */}
      {mobile && (
        <div className="fixed inset-x-0 bottom-0 z-30 flex gap-2.5 border-t border-border bg-surface/95 px-4 pt-2.5 pb-[max(0.75rem,env(safe-area-inset-bottom))] backdrop-blur-xl [&_button]:h-12 [&_button]:text-base">
          {pb.list.length > 0 && (
            <div className="min-w-0 flex-[1.4] [&>button]:w-full">
              <PlayButton pb={pb} />
            </div>
          )}
          {sub ? (
            <SubscriptionMenu anime={anime} className="min-w-0 flex-1" />
          ) : (
            <FollowButton anime={anime} followed={false} size="lg" variant={pb.list.length ? "outline" : "primary"} className="min-w-0 flex-1" />
          )}
        </div>
      )}
    </div>
  );
}

/** 下一集提示：多久之后、第几集、星期几几点 */
function NextUp({ next }: { next: NonNullable<ReturnType<typeof nextEpisode>> }) {
  const { t } = useTranslation();
  const now = useNow();
  const left = next.at.getTime() - now.getTime();
  const when = left >= 86_400_000 ? t("anime.inDays", { count: Math.ceil(left / 86_400_000) }) : t("anime.inHours", { count: Math.max(1, Math.ceil(left / 3_600_000)) });
  return (
    <div className="flex items-center gap-3 self-start rounded-lg bg-accent-soft py-2.5 pr-3.5 pl-3">
      <span aria-hidden className="grid size-8 place-items-center rounded-lg bg-accent text-accent-fg">
        <CalendarClock className="size-4" />
      </span>
      <span>
        <span className="block text-xs font-semibold text-accent">{t("anime.nextIn", { when })}</span>
        <span className="block font-bold">{t("anime.nextAt", { n: next.n, weekday: t(`schedule.weekday.${next.weekday}` as "schedule.weekday.1"), time: next.time })}</span>
      </span>
    </div>
  );
}

/**
 * 追番状态按钮：标签就是当前状态（追番中 / 已暂停 / 已归档），点开是追番相关的全部操作。
 * 取消追番会删除文件，放在菜单最下面、用危险色，并且仍要二次确认
 */
export function SubscriptionMenu({ anime, className }: { anime: AnimeDetail; className?: string }) {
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
        title={displayName(anime)}
        trigger={
          <Button size="lg" variant="outline" className={cn("bg-surface/70 backdrop-blur-sm", className)} aria-label={label}>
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
        <AlertDialog.Content className={cn("fixed top-1/2 left-1/2 z-50 w-[min(440px,90vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop", sheetOnMobile)}>
          <AlertDialog.Title className="text-base font-semibold mobile:text-[17px]">{t("follow.unfollowConfirmTitle", { name })}</AlertDialog.Title>
          <AlertDialog.Description className="mt-2 text-[13px] text-fg-muted mobile:text-sm">
            {t("follow.unfollowDeleteDesc")}
          </AlertDialog.Description>
          {/* 手机：危险按钮在上、取消在下，各占满一行 */}
          <div className="mt-6 flex justify-end gap-2 mobile:flex-col-reverse mobile:[&>*]:h-12 mobile:[&>*]:w-full mobile:[&>*]:text-base">
            <AlertDialog.Cancel asChild>
              <Button variant="ghost" className="mobile:bg-surface-3">{t("common.cancel")}</Button>
            </AlertDialog.Cancel>
            <AlertDialog.Action asChild>
              <Button variant="danger" className="mobile:bg-danger mobile:text-white" onClick={onConfirm}>
                {t("follow.unfollowConfirm")}
              </Button>
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
