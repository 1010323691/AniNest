import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertCircle, Archive, ArrowDownWideNarrow, Check, Compass, Ellipsis, FolderInput, FolderOpen, Heart, Link2, Pause, Play, RefreshCw } from "lucide-react";
import { Link } from "react-router";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { useIsOnlineMode } from "@/hooks/useWatchMode";
import { useOnlineEpisodes } from "@/features/online/online-entry";
import { episodeLabel } from "@/features/online/online-store";
import { Page } from "@/components/page";
import { AnimeGrid, AnimeGridSkeleton } from "@/components/anime/anime-card";
import { Cover } from "@/components/anime/cover";
import { EmptyState } from "@/components/feedback/empty-state";
import { ErrorState } from "@/components/feedback/error-state";
import { Button } from "@/components/ui/button";
import { Menu, MenuItem } from "@/components/ui/menu";
import { SearchInput } from "@/components/ui/search-input";
import { Select } from "@/components/ui/select";
import { useSubscriptions } from "@/hooks/useSubscriptions";
import { formatBytes, formatDuration } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useIsMobile, useIsTouch } from "@/hooks/useMedia";
import { InfoTip } from "@/components/ui/info-tip";
import { Sheet, SheetItem } from "@/components/ui/sheet";
import { MobileTopBar, TopBarIcon } from "@/components/mobile/top-bar";
import { TextTabs } from "@/components/mobile/text-tabs";
import { chooseDirectory } from "@/components/directory-picker";
import { ipc } from "@/services/ipc";
import { isAndroid, isDesktopLocal } from "@/services/runtime";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { LibraryEntry, ScanReport } from "@/types/library";
import { useLibraryPlayback } from "./episodes";
import { HeldDownloadsButton } from "@/features/download/held-downloads";
import { MatchDialog } from "./match-dialog";
import { ALWAYS_SHOWN, FILTERS, matchesFilter, matchesSearch, mergeShelf, sortShelf, subscriptionMeta, timeOf, type ShelfFilter, type ShelfItem, type ShelfSort } from "./shelf";

/** 有 Bangumi 条目的番在番剧详情页播放；未识别的本地番剧用单独的页面 */
export const libraryLink = (e: Pick<LibraryEntry, "animeId" | "title">) =>
  e.animeId != null ? `/anime/${e.animeId}` : `/library/item?${new URLSearchParams({ title: e.title })}`;

/**
 * 我的番剧：追番列表与媒体库合在一页。一部番一张卡——已追还没下载的、有文件没追的、未识别的本地番都在同一个网格里，
 * 用筛选区分；点进去都是同一个番剧详情页（未识别的除外，它没有 Bangumi 条目）
 */
export function LibraryPage() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const library = useQuery<LibraryEntry[], AppError>({ queryKey: queryKeys.library, queryFn: ipc.listLibrary });
  const subs = useSubscriptions();
  const [busy, setBusy] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [keyword, setKeyword] = useState("");
  const [filter, setFilter] = useState<ShelfFilter>("all");
  const [sort, setSort] = useState<ShelfSort>("played");
  const touch = useIsTouch();

  const done = (r: ScanReport | null) => {
    void qc.invalidateQueries({ queryKey: queryKeys.library });
    void qc.invalidateQueries({ queryKey: queryKeys.subscriptions });
    if (!r) return;
    // 导入会自动匹配番剧并追番：写明认出了几部、追了几部、还有几部要去「未识别」里手动确认
    const notes = [
      r.matched ? t("library.autoMatched", { count: r.matched }) : null,
      r.followed ? t("library.autoFollowed", { count: r.followed }) : null,
      r.unmatched ? t(touch ? "library.needsMatchTouch" : "library.needsMatch", { count: r.unmatched }) : null,
      r.missing ? t("library.missing", { count: r.missing }) : null,
    ].filter(Boolean);
    toast.success(t("library.scanDone", { added: r.added }), notes.length ? notes.join("；") : undefined);
    // 有没认出的番：直接切到「未识别」，在卡片上就地匹配
    if (r.unmatched) setFilter("unmatched");
  };
  // 打开页面时在后台自动同步一次媒体库（登记手动放进来的文件、标出已不存在的文件）；没有变化时不打扰，有变化才提示
  const { mutate: autoScan } = useMutation<ScanReport, AppError>({
    mutationFn: ipc.scanLibrary,
    onSuccess: (r) => {
      void qc.invalidateQueries({ queryKey: queryKeys.library });
      if (r.added || r.missing || r.followed) done(r);
    },
  });
  // 开发模式下 StrictMode 会把 effect 执行两遍：用 ref 保证每次打开只扫一次，避免两次扫描并发登记同一文件
  const scanned = useRef(false);
  useEffect(() => {
    if (isAndroid || scanned.current) return;
    scanned.current = true;
    autoScan();
  }, [autoScan]);

  const importFolder = async () => {
    setBusy(true);
    try {
      const dir = await chooseDirectory(t("library.importTitle"));
      if (dir) done(await ipc.importFolder(dir));
    } catch (e) {
      toast.error(t("library.scanFailed"), (e as AppError).message);
    } finally {
      setBusy(false);
    }
  };
  const refreshAll = async () => {
    setRefreshing(true);
    try {
      await ipc.refreshAllSubscriptions();
      toast.info(t("subscription.refreshStarted"));
    } catch (e) {
      toast.error(t("follow.refreshFailed"), (e as AppError).message);
    } finally {
      window.setTimeout(() => setRefreshing(false), 1500);
    }
  };
  const openFolder = () => ipc.openLocation("library").catch((e: AppError) => toast.error(t("common.errorTitle"), e.message));

  const items = useMemo(() => mergeShelf(subs.data ?? [], library.data ?? []), [subs.data, library.data]);
  const counts = useMemo(() => Object.fromEntries(FILTERS.map((f) => [f, items.filter((i) => matchesFilter(i, f)).length])) as Record<ShelfFilter, number>, [items]);
  const shown = useMemo(() => sortShelf(items.filter((i) => matchesFilter(i, filter) && matchesSearch(i, keyword)), sort), [items, filter, keyword, sort]);
  const activeSubs = (subs.data ?? []).some((s) => s.archivedAt == null && s.status !== "paused");
  const pending = library.isPending || subs.isPending;
  const failed = library.error ?? subs.error;
  // 筛选项：固定的四个，加上数量大于 0 的（或当前选中的），免得一排空筛选
  const visibleFilters = FILTERS.filter((f) => ALWAYS_SHOWN.includes(f) || counts[f] > 0 || f === filter);
  // 继续观看：看过、还有没看完的集，最近播放的在前
  // 在线追番模式：只有在线进度的追番也算（按剧集级共享进度），卡片走统一播放入口
  const online = useIsOnlineMode();
  const resumable = useMemo(() => {
    const at = (i: ShelfItem) => Math.max(timeOf(i.local?.lastPlayed), timeOf(i.sub?.lastWatchedAt));
    return items
      .filter((i) => (i.local?.lastPlayed && i.local.unwatched > 0) || (online && i.sub?.lastWatchedAt && i.sub.archivedAt == null))
      .sort((a, b) => at(b) - at(a));
  }, [items, online]);
  const following = (subs.data ?? []).filter((s) => s.archivedAt == null).length;
  const used = (library.data ?? []).reduce((n, e) => n + e.totalSize, 0);
  const subtitle = items.length
    ? [t("library.count", { count: counts.all }), following ? t("library.followingCount", { count: following }) : null, used ? t("library.used", { size: formatBytes(used) }) : null].filter(Boolean).join(" · ")
    : t("pages.library.subtitle");

  const mobile = useIsMobile();
  // 手机：下拉刷新 = 重新同步媒体库并重读列表
  const pullRefresh = () => Promise.all([library.refetch(), subs.refetch(), isAndroid ? null : ipc.scanLibrary().catch(() => null)]);

  const [manageOpen, setManageOpen] = useState(false);
  const sortOptions = [
    { value: "played" as const, label: t("library.sortPlayed") },
    { value: "added" as const, label: t("library.sortAdded") },
    { value: "title" as const, label: t("library.sortTitle") },
    { value: "size" as const, label: t("library.sortSize") },
  ];
  // 手机：顶栏（搜索 + 排序与管理）+ 筛选文字 Tab，吸顶
  const mobileHeader = (
    <>
      <MobileTopBar
        actions={
          <TopBarIcon label={t("library.sortManage")} onClick={() => setManageOpen(true)}>
            {busy || refreshing ? <RefreshCw className="animate-spin" /> : <ArrowDownWideNarrow />}
          </TopBarIcon>
        }
      >
        <SearchInput pill value={keyword} onChange={setKeyword} placeholder={t("library.searchPlaceholder")} />
      </MobileTopBar>
      {items.length > 0 && (
        <TextTabs aria-label={t("library.filterGroup")} value={filter} onChange={setFilter} options={visibleFilters.map((f) => ({ value: f, label: t(`library.filters.${f}`), count: counts[f] }))} />
      )}
    </>
  );

  const importButton = !isAndroid && (
    <Button variant={items.length ? "primary" : "outline"} onClick={() => void importFolder()} disabled={busy}>
      <FolderInput />
      {t("library.import")}
    </Button>
  );

  return (
    <Page
      title={t("pages.library.title")}
      subtitle={subtitle}
      onRefresh={pullRefresh}
      mobileHeader={mobileHeader}
      actions={
        mobile ? undefined : (
        <>
          <HeldDownloadsButton />
          {importButton}
          {/* 次要操作收进「更多」：网页版的文件在服务器上，浏览器里打不开本地目录 */}
          {(isDesktopLocal() || activeSubs) && (
            <Menu
              align="end"
              trigger={
                <Button variant="outline" size="icon" aria-label={t("library.more")} title={t("library.more")}>
                  {refreshing ? <RefreshCw className="animate-spin" /> : <Ellipsis />}
                </Button>
              }
            >
              {isDesktopLocal() && (
                <MenuItem onSelect={() => void openFolder()}>
                  <FolderOpen />
                  {t("library.openFolder")}
                </MenuItem>
              )}
              {activeSubs && (
                <MenuItem disabled={refreshing} onSelect={() => void refreshAll()}>
                  <RefreshCw />
                  {t("subscription.refreshAll")}
                </MenuItem>
              )}
            </Menu>
          )}
        </>
        )
      }
    >
      {mobile && <HeldDownloadsButton className="mb-3 h-11 w-full" />}
      {pending ? (
        <AnimeGridSkeleton count={6} />
      ) : failed ? (
        <ErrorState
          message={failed.message}
          onRetry={() => {
            void library.refetch();
            void subs.refetch();
          }}
        />
      ) : items.length === 0 ? (
        <EmptyState
          illustration="library"
          title={t("pages.library.emptyTitle")}
          description={t(isAndroid ? "android.emptyLibrary" : "pages.library.emptyDesc")}
          action={
            <div className="flex flex-wrap justify-center gap-2">
              <Button variant="primary" asChild>
                <Link to="/discovery">
                  <Compass />
                  {t("pages.library.emptyAction")}
                </Link>
              </Button>
              {importButton}
            </div>
          }
        />
      ) : (
        <>
          {resumable.length > 0 && <ContinueRow items={resumable} />}
          {mobile && (
            <div className="mb-2.5 flex items-center justify-between px-1">
              <h2 className="text-[15px] font-bold">{sortOptions.find((o) => o.value === sort)?.label}</h2>
              <span className="text-xs text-fg-subtle">{subtitle}</span>
            </div>
          )}
          {!mobile && (
          <div className="mb-5 flex flex-wrap items-center gap-x-3 gap-y-3 mobile:mb-4 mobile:flex-col mobile:flex-nowrap mobile:items-stretch">
            {/* 筛选：带计数的分段控件；出错、缺集等异常类只在有的时候出现。手机上改为可横滑的 Chip 行，放在搜索下方 */}
            <div
              role="group"
              aria-label={t("library.filterGroup")}
              className="flex flex-wrap gap-0.5 rounded-lg bg-surface-3 p-0.5 mobile:no-scrollbar mobile:order-2 mobile:-mx-4 mobile:flex-nowrap mobile:gap-2 mobile:overflow-x-auto mobile:rounded-none mobile:bg-transparent mobile:px-4 mobile:py-0"
            >
              {visibleFilters.map((f) => {
                const alert = (f === "missing" || f === "error") && counts[f] > 0;
                return (
                  <button
                    key={f}
                    type="button"
                    aria-pressed={filter === f}
                    onClick={() => setFilter(f)}
                    className={cn(
                      "flex h-8 items-center gap-1.5 rounded-md px-3 text-[13px] whitespace-nowrap transition-colors duration-150",
                      "mobile:h-9 mobile:shrink-0 mobile:rounded-full mobile:border mobile:px-3.5 mobile:text-sm mobile:shadow-none",
                      filter === f
                        ? "bg-surface-2 font-medium text-fg shadow-card mobile:border-accent mobile:bg-accent mobile:font-semibold mobile:text-accent-fg"
                        : "text-fg-muted hover:text-fg mobile:border-border-strong mobile:bg-surface-2 mobile:text-fg",
                    )}
                  >
                    {t(`library.filters.${f}`)}
                    <span className={cn("text-xs tabular-nums", alert ? "font-semibold text-warning" : "text-fg-subtle", filter === f && "mobile:text-accent-fg/80")}>{counts[f]}</span>
                  </button>
                );
              })}
            </div>
            <div className="ml-auto flex items-center gap-2 mobile:order-1 mobile:ml-0">
              <SearchInput value={keyword} onChange={setKeyword} placeholder={t("library.searchPlaceholder")} className="w-52 mobile:w-auto mobile:min-w-0 mobile:flex-1" />
              <Select
                aria-label={t("library.sort")}
                value={sort}
                onChange={setSort}
                className="min-w-32 mobile:min-w-0 mobile:shrink-0"
                options={[
                  { value: "played", label: t("library.sortPlayed") },
                  { value: "added", label: t("library.sortAdded") },
                  { value: "title", label: t("library.sortTitle") },
                  { value: "size", label: t("library.sortSize") },
                ]}
              />
            </div>
          </div>
          )}
          {shown.length ? (
            mobile ? (
              // 手机：固定 3 列海报
              <div className="grid grid-cols-3 gap-x-2 gap-y-3">
                {shown.map((i) => (
                  <ShelfCard key={i.key} item={i} />
                ))}
              </div>
            ) : (
              <AnimeGrid>
                {shown.map((i) => (
                  <ShelfCard key={i.key} item={i} />
                ))}
              </AnimeGrid>
            )
          ) : (
            <p className="rounded-xl border border-dashed border-border-strong px-5 py-10 text-center text-[13px] text-fg-muted">
              {keyword ? t("library.noMatch", { keyword }) : t("library.noFiltered")}
            </p>
          )}
        </>
      )}
      {mobile && (
        <Sheet open={manageOpen} onOpenChange={setManageOpen} title={t("library.sortManage")}>
          <div className="flex flex-col">
            {sortOptions.map((o) => (
              <SheetItem
                key={o.value}
                onSelect={() => {
                  setSort(o.value);
                  setManageOpen(false);
                }}
                hint={sort === o.value ? <Check className="size-5 text-accent" /> : undefined}
              >
                <span className={cn(sort === o.value && "font-semibold text-accent")}>{o.label}</span>
              </SheetItem>
            ))}
          </div>
          <div className="mt-3 flex flex-col rounded-xl bg-surface-3/60 px-3">
            {!isAndroid && <SheetItem
              disabled={busy}
              onSelect={() => {
                setManageOpen(false);
                void importFolder();
              }}
            >
              <FolderInput />
              {t("library.import")}
            </SheetItem>}
            {activeSubs && (
              <SheetItem
                disabled={refreshing}
                onSelect={() => {
                  setManageOpen(false);
                  void refreshAll();
                }}
              >
                <RefreshCw />
                {t("subscription.refreshAll")}
              </SheetItem>
            )}
          </div>
        </Sheet>
      )}
    </Page>
  );
}

/** 继续观看的卡片最窄宽度与间距：按容器宽度算出一行放得下几张，只显示这么多，不换行也不横向滚动 */
const CONTINUE_MIN = 320;
const CONTINUE_GAP = 16;

function ContinueRow({ items }: { items: ShelfItem[] }) {
  const { t } = useTranslation();
  const online = useIsOnlineMode();
  const mobile = useIsMobile();
  const row = useRef<HTMLDivElement>(null);
  const [cols, setCols] = useState(3);
  useEffect(() => {
    const el = row.current;
    if (!el) return;
    const ro = new ResizeObserver(([entry]) => {
      const w = entry?.contentRect.width ?? 0;
      setCols(Math.max(1, Math.floor((w + CONTINUE_GAP) / (CONTINUE_MIN + CONTINUE_GAP))));
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  if (mobile) {
    // 手机：横滑卡片行，每张 280px，按住左右滑动查看全部
    // 手机：白底块里横滑小卡（封面 + 标题 + 看到哪 + 继续播放），一点即播
    return (
      <section className="mb-3 flex flex-col gap-3 rounded-xl bg-surface-2 px-3 py-3.5" aria-label={t("library.continueWatching")}>
        <div className="flex items-center justify-between">
          <h2 className="text-base font-bold">{t("library.continueWatching")}</h2>
        </div>
        <div className="no-scrollbar -mx-3 flex snap-x scroll-px-3 gap-2 overflow-x-auto px-3">
          {items.slice(0, 12).map((i) => (online && i.animeId != null ? <OnlineContinueChip key={i.key} item={i} animeId={i.animeId} /> : <ContinueChip key={i.key} item={i} />))}
        </div>
      </section>
    );
  }
  return (
    <section className="mb-8" aria-label={t("library.continueWatching")}>
      <h2 className="mb-3 text-base font-semibold">{t("library.continueWatching")}</h2>
      {/* 列数固定为放得下的张数：只有一两部时卡片保持原宽，不会被拉满 */}
      <div ref={row} className="grid gap-4" style={{ gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))` }}>
        {items.slice(0, cols).map((i) => (online && i.animeId != null ? <OnlineContinueCard key={i.key} item={i} animeId={i.animeId} /> : <ContinueCard key={i.key} item={i} />))}
      </div>
    </section>
  );
}

/** 手机继续观看的一张小卡：整张可点，点了接着播 */
function ContinueChip({ item }: { item: ShelfItem }) {
  const { t } = useTranslation();
  const pb = useLibraryPlayback(item.animeId, item.local?.title ?? item.title);
  const next = pb.next;
  const pos = next?.position ?? 0;
  const dur = next?.duration ?? 0;
  const started = !!next && !next.finished && pos > 5;
  const label = !next ? "" : next.episode == null ? t("player.play") : started ? t("library.epAt", { n: next.episode, time: formatDuration(pos) }) : t("library.epShort", { n: next.episode });
  const ratio = started && dur > 0 ? Math.min(1, pos / dur) : 0;
  return (
    <button
      type="button"
      disabled={!next || !pb.canPlay}
      onClick={() => next && pb.play(next)}
      className="flex w-[250px] shrink-0 snap-start gap-2.5 rounded-lg bg-surface-3/70 p-2 text-left active:bg-surface-3 disabled:opacity-60"
    >
      <span className="relative h-16 w-12 shrink-0 overflow-hidden rounded-md">
        <Cover src={item.cover} alt="" className="size-full" />
        {ratio > 0 && (
          <span aria-hidden className="absolute inset-x-0 bottom-0 h-0.5 bg-black/25">
            <span className="block h-full bg-accent" style={{ width: `${ratio * 100}%` }} />
          </span>
        )}
      </span>
      <span className="flex min-w-0 flex-col justify-center gap-0.5">
        <b className="truncate text-sm font-semibold">{item.title}</b>
        <span className="truncate text-xs text-fg-muted tabular-nums">{label}</span>
        <span className="flex items-center gap-1 text-xs font-medium text-accent">
          <Play className="size-3 fill-current" />
          {t("library.resume")}
        </span>
      </span>
    </button>
  );
}

/** 继续观看的一张横卡：封面、看到哪一集、本集进度、剩余时长，右下「继续」直接接着播 */
function ContinueCard({ item }: { item: ShelfItem }) {
  const { t } = useTranslation();
  const pb = useLibraryPlayback(item.animeId, item.local?.title ?? item.title);
  const next = pb.next;
  const pos = next?.position ?? 0;
  const dur = next?.duration ?? 0;
  const started = !!next && !next.finished && pos > 5;
  const label = !next ? "" : next.episode == null ? t("player.play") : started ? t("library.epAt", { n: next.episode, time: formatDuration(pos) }) : t("library.epUp", { n: next.episode });
  const ratio = started && dur > 0 ? Math.min(1, pos / dur) : 0;
  const left = started && dur > pos ? Math.max(1, Math.round((dur - pos) / 60)) : null;
  const fresh = item.local?.newEpisodes ?? 0;
  const note = [left != null ? t("library.minutesLeft", { count: left }) : null, fresh > 0 ? t("library.newBadge", { count: fresh }) : null].filter(Boolean).join(" · ");
  return (
    <div className="group flex min-w-0 gap-3.5 rounded-xl bg-surface-2 p-3 shadow-card transition-[transform,box-shadow] duration-200 ease-out hover:-translate-y-0.5 hover:shadow-pop">
      <Link to={libraryLink(item)} tabIndex={-1} aria-hidden className="shrink-0">
        <Cover src={item.cover} alt="" className="h-[104px] w-[72px] rounded-lg" />
      </Link>
      <div className="flex min-w-0 flex-1 flex-col">
        <Link to={libraryLink(item)} className="truncate text-[15px] leading-snug font-semibold transition-colors hover:text-accent" title={item.title}>
          {item.title}
        </Link>
        <p className="mt-1 truncate text-[13px] text-fg-muted tabular-nums mobile:text-sm">{label}</p>
        <div className="mt-2.5 h-1 overflow-hidden rounded-full bg-surface-3">
          <div className="h-full rounded-full bg-accent" style={{ width: `${ratio * 100}%` }} />
        </div>
        <div className="mt-auto flex items-center gap-2 pt-2">
          <span className="min-w-0 flex-1 truncate text-xs text-fg-subtle tabular-nums">{note}</span>
          <Button
            size="sm"
            variant="secondary"
            className="group-hover:bg-accent group-hover:text-accent-fg mobile:h-9 mobile:bg-accent mobile:px-3.5 mobile:text-sm mobile:text-accent-fg"
            disabled={!next || !pb.canPlay}
            onClick={() => next && pb.play(next)}
          >
            <Play className="fill-current" />
            {t("library.continue")}
          </Button>
        </div>
      </div>
    </div>
  );
}

/**
 * 一部番的卡片。封面上只放需要一眼看到的：左上「N 集新」，右上追番状态（出错 / 缺集醒目，追番中只是一枚小图标）；
 * 观看状态挪到封面下方：一行文字加一条细进度条。未识别的番悬停时在封面底部出现「匹配番剧」，就地匹配
 */
function ShelfCard({ item }: { item: ShelfItem }) {
  const { t } = useTranslation();
  const online = useIsOnlineMode();
  const touch = useIsTouch();
  const mobile = useIsMobile();
  const { sub, local } = item;
  const unmatched = item.animeId == null;
  const localMeta = local ? `${t("library.episodes", { count: local.episodes })} · ${formatBytes(local.totalSize)}` : "";
  // 追番还没找到资源（「已完结」「正在查找资源」）但本地已有文件的（比如导入后才追的），本地文件更有信息量
  const idle = !!sub && !sub.archivedAt && sub.status !== "paused" && !sub.lastError && !sub.missingEpisodes.length && !sub.downloadedEpisodes.length && !sub.selectedEpisodes.length;
  const played = !!local?.lastPlayed;
  const done = !!local && local.unwatched === 0 && local.watched > 0;
  // 状态行：看过的写看到哪一集，没看过的写追番状态，都没有写「未开始」
  const status = local?.trashPending
    ? t("library.trashPending")
    : played && local ? watchLabel(local, t) : sub && !(idle && local) ? subscriptionMeta(sub, t, online) : local ? t("library.notStarted") : "";
  const progress = local && local.episodes > 0 ? Math.min(1, local.watched / local.episodes) : 0;

  if (mobile) {
    // 手机：3:4 封面；左上「N 集新」，右上状态徽标；封面底部渐变压「看到 N / 共 N 集」与细进度
    const watchShort = done ? t("library.allWatched") : local?.lastEpisode != null ? t("library.watchedShort", { n: local.lastEpisode }) : local ? t("library.notWatched") : null;
    return (
      <div className={cn("relative min-w-0", sub?.status === "paused" && "opacity-60")}>
        <Link to={libraryLink(item)} className="flex flex-col gap-1.5 rounded-lg outline-offset-4 transition-transform active:scale-[0.97]" aria-label={item.title}>
          <div className="relative overflow-hidden rounded-lg">
            <Cover src={item.cover} alt={item.title} className="aspect-[3/4] rounded-lg ring-1 ring-border" />
            {local && local.newEpisodes > 0 && (
              <span className="absolute top-1.5 left-1.5 flex h-[18px] items-center rounded bg-accent px-1.5 text-[11px] font-semibold text-accent-fg">{t("library.newBadge", { count: local.newEpisodes })}</span>
            )}
            {local && (
              <div className="pointer-events-none absolute inset-x-0 bottom-0 flex items-end justify-between gap-1 bg-gradient-to-t from-black/65 to-transparent px-1.5 pt-5 pb-1 text-[11px] whitespace-nowrap text-white tabular-nums">
                <span className="truncate">{watchShort}</span>
                <span>{t("library.episodes", { count: local.episodes })}</span>
              </div>
            )}
            {local && local.episodes > 0 && progress > 0 && (
              <span aria-hidden className="absolute inset-x-0 bottom-0 h-0.5 bg-white/30">
                <span className={cn("block h-full", done ? "bg-success" : "bg-accent")} style={{ width: `${progress * 100}%` }} />
              </span>
            )}
          </div>
          <h3 className="line-clamp-2 min-h-[2.7em] text-[13.5px] leading-[1.35]" title={item.title}>
            {item.title}
          </h3>
          <p className={cn("flex min-w-0 items-center gap-1 text-[11.5px]", done ? "font-medium text-success" : "text-fg-subtle")}>
            {done && <Check className="size-3 shrink-0" strokeWidth={3} />}
            <span className="line-clamp-2 min-w-0">{status}</span>
          </p>
        </Link>
        <StatusBadge item={item} tappable />
        {unmatched && (
          <div className="mt-1.5">
            <MatchDialog
              title={item.title}
              stay
              trigger={
                <Button size="sm" variant="secondary" className="h-9 w-full bg-accent-soft text-[13px] text-accent">
                  <Link2 />
                  {t("library.matchShort")}
                </Button>
              }
            />
          </div>
        )}
      </div>
    );
  }

  return (
    <div className={cn("group relative", sub?.status === "paused" && "opacity-60 transition-opacity hover:opacity-100")}>
      <Link to={libraryLink(item)} className="flex flex-col gap-2.5 rounded-lg outline-offset-4" aria-label={item.title}>
        <div className="relative">
          <Cover src={item.cover} alt={item.title} className="aspect-[2/3] rounded-lg shadow-card ring-1 ring-border transition-[transform,box-shadow] duration-200 ease-out group-hover:-translate-y-1 group-hover:shadow-pop" />
          {local && local.newEpisodes > 0 && (
            <span className="absolute top-2 left-2 flex items-center gap-1 rounded-full bg-white/95 py-0.5 pr-2 pl-1.5 text-[11px] font-semibold text-accent shadow-card">
              <span aria-hidden className="size-1.5 rounded-full bg-accent" />
              {t("library.newBadge", { count: local.newEpisodes })}
            </span>
          )}
          {!touch && <StatusBadge item={item} />}
        </div>
        <div className="min-w-0 px-0.5">
          <h3 className="truncate text-[13.5px] leading-snug font-medium mobile:line-clamp-2 mobile:text-sm mobile:whitespace-normal" title={item.title}>
            {item.title}
          </h3>
          <div className="mt-1 flex items-center gap-2 text-xs">
            <span className={cn("flex min-w-0 items-center gap-1 truncate", done ? "font-medium text-success" : played ? "text-fg-muted" : "text-fg-subtle")}>
              {done && <Check className="size-3 shrink-0" strokeWidth={3} />}
              <span className="truncate">{status}</span>
            </span>
            {played && localMeta && !mobile && <span className="ml-auto shrink-0 text-fg-subtle tabular-nums">{localMeta}</span>}
          </div>
          {/* 手机卡片窄：集数与大小单独一行 */}
          {played && localMeta && mobile && <p className="mt-0.5 truncate text-xs text-fg-muted tabular-nums">{localMeta}</p>}
          {local && local.episodes > 0 && (
            <div aria-hidden className="mt-1.5 h-[3px] overflow-hidden rounded-full bg-surface-3">
              <div className={cn("h-full rounded-full", done ? "bg-success" : "bg-accent")} style={{ width: `${progress * 100}%` }} />
            </div>
          )}
        </div>
      </Link>
      {/* 触屏：状态徽标放在链接外面，点一下看含义，不会误进详情页 */}
      {touch && <StatusBadge item={item} tappable />}
      {/* 放在链接外面：对话框里的点击会沿 React 树冒泡，放进链接会顺带跳转 */}
      {unmatched && touch && (
        <div className="mt-2">
          <MatchDialog
            title={item.title}
            stay
            trigger={
              <Button size="sm" variant="secondary" className="h-10 w-full bg-accent-soft text-[14px] text-accent">
                <Link2 />
                {t("library.matchShort")}
              </Button>
            }
          />
        </div>
      )}
      {unmatched && !touch && (
        <div className="pointer-events-none absolute inset-x-2 top-0 flex aspect-[2/3] items-end pb-2 opacity-0 transition-opacity group-focus-within:pointer-events-auto group-focus-within:opacity-100 group-hover:pointer-events-auto group-hover:opacity-100">
          <MatchDialog
            title={item.title}
            stay
            trigger={
              <Button size="sm" variant="primary" className="w-full shadow-card">
                <Link2 />
                {t("library.match")}
              </Button>
            }
          />
        </div>
      )}
    </div>
  );
}

/** 封面右上角：出错或缺集 > 未识别 > 归档 > 暂停 > 追番中；没追的已识别番不显示 */
function StatusBadge({ item, tappable }: { item: ShelfItem; tappable?: boolean }) {
  const { t } = useTranslation();
  const { sub } = item;
  const round = "absolute top-2 right-2 flex size-6 items-center justify-center rounded-full shadow-card";
  const icon = (label: string, className: string, children: ReactNode) =>
    tappable ? (
      // 触屏：徽标本身 24px，外扩出 44px 的点击区，点开说明气泡（替代悬停的 title）
      <InfoTip label={label} content={label} className="absolute top-0 right-0 size-11 justify-end p-2">
        <span className={cn("flex size-6 items-center justify-center rounded-full shadow-card", className)}>{children}</span>
      </InfoTip>
    ) : (
      <span title={label} aria-label={label} className={cn(round, className)}>
        {children}
      </span>
    );
  if (sub && (sub.lastError || sub.missingEpisodes.length)) {
    const label = sub.lastError ? t("subscription.hasError") : t("subscription.missingCount", { count: sub.missingEpisodes.length });
    return icon(label, "bg-amber-500 text-white", <AlertCircle className="size-4" strokeWidth={2.4} />);
  }
  if (item.animeId == null) {
    const tag = "rounded-md bg-black/60 px-1.5 py-0.5 text-[11px] font-medium text-white shadow-card backdrop-blur-sm";
    if (tappable)
      return (
        <InfoTip label={t("library.filters.unmatched")} content={t("library.unmatchedHint")} className="absolute top-0 right-0 h-11 items-start p-2">
          <span className={cn(tag, "text-xs")}>{t("library.filters.unmatched")}</span>
        </InfoTip>
      );
    return <span className={cn("absolute top-2 right-2", tag)}>{t("library.filters.unmatched")}</span>;
  }
  if (!sub) return null;
  if (sub.archivedAt) return icon(t("follow.archived"), "bg-black/55 text-white backdrop-blur-sm", <Archive className="size-3.5" />);
  if (sub.status === "paused") return icon(t("follow.paused"), "bg-black/55 text-white backdrop-blur-sm", <Pause className="size-3.5 fill-current" />);
  return icon(t("follow.following"), "bg-black/45 text-white backdrop-blur-sm", <Heart className="size-3.5 fill-current" />);
}

/** 看到哪一集：全部看完写「已看完」；最近那集没有集号时写「看过部分」 */
function watchLabel(entry: LibraryEntry, t: TFunction): string {
  if (entry.unwatched === 0 && entry.watched > 0) return t("library.allWatched");
  if (entry.lastEpisode != null) return t(entry.lastFinished ? "library.finishedEp" : "library.watchingEp", { n: entry.lastEpisode });
  return t("library.inProgress");
}

/** 在线追番模式的继续观看：按共享剧集进度找下一集，点了走统一入口（本地优先，没有时选源） */
function useOnlineContinue(animeId: number, title: string) {
  const { t } = useTranslation();
  const online = useOnlineEpisodes(animeId, title);
  const target = online?.resume ?? null;
  const pos = target?.progress && !target.progress.finished ? target.progress.position : 0;
  const dur = target?.progress?.duration ?? 0;
  const started = pos > 5;
  const ep = target ? episodeLabel(target.key, t) : "";
  return {
    target,
    started,
    ratio: started && dur > 0 ? Math.min(1, pos / dur) : 0,
    left: started && dur > pos ? Math.max(1, Math.round((dur - pos) / 60)) : null,
    label: !target ? "" : started ? `${ep} · ${formatDuration(pos)}` : ep,
    play: () => target && online?.playKey(target.key, target.title),
    pending: !!online?.pending,
  };
}

function OnlineContinueChip({ item, animeId }: { item: ShelfItem; animeId: number }) {
  const { t } = useTranslation();
  const c = useOnlineContinue(animeId, item.title);
  return (
    <button
      type="button"
      disabled={!c.target || c.pending}
      onClick={c.play}
      className="flex w-[250px] shrink-0 snap-start gap-2.5 rounded-lg bg-surface-3/70 p-2 text-left active:bg-surface-3 disabled:opacity-60"
    >
      <span className="relative h-16 w-12 shrink-0 overflow-hidden rounded-md">
        <Cover src={item.cover} alt="" className="size-full" />
        {c.ratio > 0 && (
          <span aria-hidden className="absolute inset-x-0 bottom-0 h-0.5 bg-black/25">
            <span className="block h-full bg-accent" style={{ width: `${c.ratio * 100}%` }} />
          </span>
        )}
      </span>
      <span className="flex min-w-0 flex-col justify-center gap-0.5">
        <b className="truncate text-sm font-semibold">{item.title}</b>
        <span className="truncate text-xs text-fg-muted tabular-nums">{c.label}</span>
        <span className="flex items-center gap-1 text-xs font-medium text-accent">
          <Play className="size-3 fill-current" />
          {t("library.resume")}
        </span>
      </span>
    </button>
  );
}

function OnlineContinueCard({ item, animeId }: { item: ShelfItem; animeId: number }) {
  const { t } = useTranslation();
  const c = useOnlineContinue(animeId, item.title);
  return (
    <div className="group flex min-w-0 gap-3.5 rounded-xl bg-surface-2 p-3 shadow-card transition-[transform,box-shadow] duration-200 ease-out hover:-translate-y-0.5 hover:shadow-pop">
      <Link to={libraryLink(item)} tabIndex={-1} aria-hidden className="shrink-0">
        <Cover src={item.cover} alt="" className="h-[104px] w-[72px] rounded-lg" />
      </Link>
      <div className="flex min-w-0 flex-1 flex-col">
        <Link to={libraryLink(item)} className="truncate text-[15px] leading-snug font-semibold transition-colors hover:text-accent" title={item.title}>
          {item.title}
        </Link>
        <p className="mt-1 truncate text-[13px] text-fg-muted tabular-nums">{c.label}</p>
        <div className="mt-2.5 h-1 overflow-hidden rounded-full bg-surface-3">
          <div className="h-full rounded-full bg-accent" style={{ width: `${c.ratio * 100}%` }} />
        </div>
        <div className="mt-auto flex items-center gap-2 pt-2">
          <span className="min-w-0 flex-1 truncate text-xs text-fg-subtle tabular-nums">{c.left != null ? t("library.minutesLeft", { count: c.left }) : ""}</span>
          <Button size="sm" variant="secondary" className="group-hover:bg-accent group-hover:text-accent-fg" disabled={!c.target || c.pending} onClick={c.play}>
            <Play className="fill-current" />
            {t("library.continue")}
          </Button>
        </div>
      </div>
    </div>
  );
}
