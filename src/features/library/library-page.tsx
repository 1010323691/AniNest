import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertCircle, Archive, Check, Compass, FolderInput, FolderOpen, Heart, Link2, Pause, Play, RefreshCw } from "lucide-react";
import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import { Page } from "@/components/page";
import { AnimeGrid, AnimeGridSkeleton } from "@/components/anime/anime-card";
import { Cover } from "@/components/anime/cover";
import { EmptyState } from "@/components/feedback/empty-state";
import { ErrorState } from "@/components/feedback/error-state";
import { Button } from "@/components/ui/button";
import { Chip } from "@/components/ui/chip";
import { SearchInput } from "@/components/ui/search-input";
import { Select } from "@/components/ui/select";
import { useSubscriptions } from "@/hooks/useSubscriptions";
import { formatBytes } from "@/lib/format";
import { cn } from "@/lib/utils";
import { chooseDirectory } from "@/components/directory-picker";
import { ipc } from "@/services/ipc";
import { isTauri } from "@/services/runtime";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { LibraryEntry, ScanReport } from "@/types/library";
import { MatchDialog } from "./match-dialog";
import { ALWAYS_SHOWN, FILTERS, matchesFilter, matchesSearch, mergeShelf, sortShelf, subscriptionMeta, type ShelfFilter, type ShelfItem, type ShelfSort } from "./shelf";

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

  const done = (r: ScanReport | null) => {
    void qc.invalidateQueries({ queryKey: queryKeys.library });
    void qc.invalidateQueries({ queryKey: queryKeys.subscriptions });
    if (!r) return;
    // 导入会自动匹配番剧并追番：写明认出了几部、追了几部、还有几部要去「未识别」里手动确认
    const notes = [
      r.matched ? t("library.autoMatched", { count: r.matched }) : null,
      r.followed ? t("library.autoFollowed", { count: r.followed }) : null,
      r.unmatched ? t("library.needsMatch", { count: r.unmatched }) : null,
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
    if (scanned.current) return;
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

  const importButton = (
    <Button variant="outline" onClick={() => void importFolder()} disabled={busy}>
      <FolderInput />
      {t("library.import")}
    </Button>
  );

  return (
    <Page
      title={t("pages.library.title")}
      subtitle={items.length ? t("library.count", { count: counts.all }) : t("pages.library.subtitle")}
      actions={
        <>
          {/* 网页版的文件在服务器上，浏览器里打不开本地目录 */}
          {isTauri && (
            <Button variant="ghost" onClick={() => void openFolder()}>
              <FolderOpen />
              {t("library.openFolder")}
            </Button>
          )}
          {activeSubs && (
            <Button variant="ghost" onClick={() => void refreshAll()} disabled={refreshing}>
              <RefreshCw className={refreshing ? "animate-spin" : undefined} />
              {t("subscription.refreshAll")}
            </Button>
          )}
          {importButton}
        </>
      }
    >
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
          description={t("pages.library.emptyDesc")}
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
          <div className="mb-6 flex flex-wrap items-center gap-2">
            {visibleFilters.map((f) => (
              <Chip key={f} active={filter === f} onClick={() => setFilter(f)}>
                {t(`library.filters.${f}`)}
                {(f === "unmatched" || f === "missing" || f === "error") && ` ${counts[f]}`}
              </Chip>
            ))}
            <div className="ml-auto flex items-center gap-2">
              <SearchInput value={keyword} onChange={setKeyword} placeholder={t("library.searchPlaceholder")} className="w-52" />
              <Select
                aria-label={t("library.sort")}
                value={sort}
                onChange={setSort}
                className="min-w-32"
                options={[
                  { value: "played", label: t("library.sortPlayed") },
                  { value: "added", label: t("library.sortAdded") },
                  { value: "title", label: t("library.sortTitle") },
                  { value: "size", label: t("library.sortSize") },
                ]}
              />
            </div>
          </div>
          {shown.length ? (
            <AnimeGrid>
              {shown.map((i) => (
                <ShelfCard key={i.key} item={i} />
              ))}
            </AnimeGrid>
          ) : (
            <p className="rounded-xl border border-dashed border-border-strong px-5 py-10 text-center text-[13px] text-fg-muted">
              {keyword ? t("library.noMatch", { keyword }) : t("library.noFiltered")}
            </p>
          )}
        </>
      )}
    </Page>
  );
}

/**
 * 一部番的卡片。封面四角各司其职：左上追番状态（或「未识别」），右上「N 集新」，左下看到第几集；
 * 副标题优先写追番状态，没追的写「N 集 · 大小」。未识别的番悬停时在封面底部出现「匹配番剧」，就地匹配
 */
function ShelfCard({ item }: { item: ShelfItem }) {
  const { t } = useTranslation();
  const { sub, local } = item;
  const unmatched = item.animeId == null;
  const localMeta = local ? `${t("library.episodes", { count: local.episodes })} · ${formatBytes(local.totalSize)}` : "";
  // 追番还没找到资源（「已完结」「正在查找资源」）但本地已有文件的（比如导入后才追的），本地文件更有信息量
  const idle = !!sub && !sub.archivedAt && sub.status !== "paused" && !sub.lastError && !sub.missingEpisodes.length && !sub.downloadedEpisodes.length && !sub.selectedEpisodes.length;
  const subtitle = sub && !(idle && local) ? subscriptionMeta(sub, t) : localMeta;

  return (
    <div className={cn("group relative", sub?.status === "paused" && "opacity-60 transition-opacity hover:opacity-100")}>
      <Link to={libraryLink(item)} className="flex flex-col gap-2.5 rounded-lg outline-offset-4" aria-label={item.title}>
        <div className="relative">
          <Cover src={item.cover} alt={item.title} className="aspect-[2/3] rounded-lg shadow-card ring-1 ring-border transition-[transform,box-shadow] duration-200 ease-out group-hover:-translate-y-1 group-hover:shadow-pop" />
          <StatusBadge item={item} />
          {local && local.newEpisodes > 0 && (
            <span className="absolute top-2 right-2 rounded-md bg-accent px-1.5 py-0.5 text-[11px] font-semibold text-accent-fg shadow-card">
              {t("library.newBadge", { count: local.newEpisodes })}
            </span>
          )}
          {/* 未识别的番悬停时，看到第几集让位给「匹配番剧」 */}
          {local && <WatchBadge entry={local} className={cn(unmatched && "transition-opacity group-hover:opacity-0 group-focus-within:opacity-0")} />}
        </div>
        <div className="min-w-0 px-0.5">
          <h3 className="truncate text-[13.5px] leading-snug font-medium" title={item.title}>
            {item.title}
          </h3>
          <p className="mt-1 truncate text-xs text-fg-subtle">{subtitle}</p>
        </div>
      </Link>
      {/* 放在链接外面：对话框里的点击会沿 React 树冒泡，放进链接会顺带跳转 */}
      {unmatched && (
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

/** 封面左上角：出错或缺集 > 未识别 > 归档 > 暂停 > 追番中；没追的已识别番不显示 */
function StatusBadge({ item }: { item: ShelfItem }) {
  const { t } = useTranslation();
  const { sub } = item;
  const round = "absolute top-2 left-2 flex size-6 items-center justify-center rounded-full shadow-card";
  const icon = (label: string, className: string, children: ReactNode) => (
    <span title={label} aria-label={label} className={cn(round, className)}>
      {children}
    </span>
  );
  if (sub && (sub.lastError || sub.missingEpisodes.length)) {
    const label = sub.lastError ? t("subscription.hasError") : t("subscription.missingCount", { count: sub.missingEpisodes.length });
    return icon(label, "bg-amber-500 text-white", <AlertCircle className="size-4" strokeWidth={2.4} />);
  }
  if (item.animeId == null) {
    return <span className="absolute top-2 left-2 rounded-md bg-black/60 px-1.5 py-0.5 text-[11px] font-medium text-white shadow-card backdrop-blur-sm">{t("library.filters.unmatched")}</span>;
  }
  if (!sub) return null;
  if (sub.archivedAt) return icon(t("follow.archived"), "bg-black/60 text-white backdrop-blur-sm", <Archive className="size-3.5" />);
  if (sub.status === "paused") return icon(t("follow.paused"), "bg-black/60 text-white backdrop-blur-sm", <Pause className="size-3.5 fill-current" />);
  return icon(t("follow.following"), "bg-accent text-accent-fg", <Heart className="size-3.5 fill-current" />);
}

/**
 * 观看进度角标：封面左下角一枚半透明深色胶囊，写明看到哪一集，比整体进度条更能回答「上次看到哪」。
 * 全部看完显示「已看完」；看过但最近那集没有集号时显示「看过部分」；没看过不显示。
 */
function WatchBadge({ entry, className }: { entry: LibraryEntry; className?: string }) {
  const { t } = useTranslation();
  if (!entry.lastPlayed) return null;
  const done = entry.unwatched === 0 && entry.watched > 0;
  const label = done
    ? t("library.allWatched")
    : entry.lastEpisode != null
      ? t(entry.lastFinished ? "library.finishedEp" : "library.watchingEp", { n: entry.lastEpisode })
      : t("library.inProgress");
  return (
    <span className={cn("absolute bottom-2 left-2 flex max-w-[calc(100%-16px)] items-center gap-1 rounded-md bg-black/60 py-[3px] pr-2 pl-1.5 text-[11px] leading-4 font-medium text-white shadow-card backdrop-blur-sm", className)}>
      {done ? <Check className="size-3 shrink-0 text-emerald-400" strokeWidth={3} /> : <Play className="size-3 shrink-0 fill-accent text-accent" />}
      <span className="truncate">{label}</span>
    </span>
  );
}
