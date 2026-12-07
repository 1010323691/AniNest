import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { CalendarDays, Check, ChevronDown, Sparkles, Star } from "lucide-react";
import { Link, useSearchParams } from "react-router";
import { useTranslation } from "react-i18next";
import { Page } from "@/components/page";
import { AnimeCard, AnimeGrid, AnimeGridSkeleton } from "@/components/anime/anime-card";
import { EmptyState } from "@/components/feedback/empty-state";
import { ErrorState } from "@/components/feedback/error-state";
import { FreshnessHint } from "@/components/feedback/freshness-hint";
import { ListLoading, ListLoadingBar } from "@/components/feedback/list-loading";
import { Button } from "@/components/ui/button";
import { SearchInput } from "@/components/ui/search-input";
import { Segmented } from "@/components/ui/segmented";
import { Select } from "@/components/ui/select";
import { Sheet, SheetItem } from "@/components/ui/sheet";
import { MobileTopBar, TopBarIcon } from "@/components/mobile/top-bar";
import { TextTabs } from "@/components/mobile/text-tabs";
import { Cover } from "@/components/anime/cover";
import { FollowButton } from "@/components/anime/follow-button";
import { displayName } from "@/types/anime";
import { useIsMobile } from "@/hooks/useMedia";
import { cn } from "@/lib/utils";
import { useQueryClient } from "@tanstack/react-query";
import { useAiringIds } from "@/hooks/useAiringIds";
import { useCacheFirst } from "@/hooks/useCacheFirst";
import { useFollowedIds } from "@/hooks/useSubscriptions";
import { recentSeasons, seasonKey, seasonOf, type SeasonKey } from "@/lib/season";
import { ipc, progressKeys } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { AppError } from "@/types/app";
import type { AnimeSummary, Page as PageOf } from "@/types/anime";

export function DiscoveryPage() {
  const { t } = useTranslation();
  const [params, setParams] = useSearchParams();
  const keyword = params.get("q") ?? "";
  const setKeyword = useCallback(
    (q: string) => setParams(q ? { q } : {}, { replace: true }),
    [setParams],
  );
  // 季度与数据放在页面这一层：副标题要写「当前季度 · 共 N 部 · 更新于…」
  const [selected, setSelected] = useState<SeasonKey>(() => seasonOf(new Date()));
  const season = useCacheFirst<AnimeSummary[]>(
    queryKeys.season(selected.year, selected.season),
    progressKeys.season(selected.year, selected.season),
    (mode) => ipc.getSeason(selected.year, selected.season, mode),
  );
  const label = useSeasonLabel();
  const count = season.query.data?.data.length;
  const qc = useQueryClient();
  // 手机下拉刷新：季度列表走手动刷新；搜索结果重新拉取。留一点时间给提示，避免一闪而过
  const onRefresh = () =>
    keyword
      ? qc.refetchQueries({ queryKey: queryKeys.search(keyword) })
      : new Promise<void>((resolve) => {
          season.refreshNow();
          window.setTimeout(resolve, 700);
        });

  const mobile = useIsMobile();
  const [olderOpen, setOlderOpen] = useState(false);
  const recent = useMemo(() => recentSeasons(4), []);
  const isRecent = recent.some((s) => seasonKey(s) === seasonKey(selected));
  const mobileHeader = (
    <>
      <MobileTopBar
        actions={
          <TopBarIcon label={t("discovery.olderSeasons")} onClick={() => setOlderOpen(true)}>
            <CalendarDays />
          </TopBarIcon>
        }
      >
        <SearchInput pill value={keyword} onChange={setKeyword} placeholder={t("discovery.searchPlaceholder")} />
      </MobileTopBar>
      {!keyword && (
        <TextTabs
          aria-label={t("discovery.season")}
          value={isRecent ? seasonKey(selected) : ""}
          onChange={(v) => {
            const found = recent.find((s) => seasonKey(s) === v);
            if (found) setSelected(found);
          }}
          options={recent.map((s, i) => ({ value: seasonKey(s), label: i === 0 ? t("discovery.thisSeason") : label(s) }))}
          trailing={
            <button type="button" onClick={() => setOlderOpen(true)} className={cn("flex h-11 items-center gap-0.5 px-2 text-sm", isRecent ? "text-fg-muted" : "font-semibold text-accent")}>
              {isRecent ? t("discovery.older") : label(selected)}
              <ChevronDown className="size-4" />
            </button>
          }
        />
      )}
    </>
  );

  return (
    <Page
      title={t("pages.discovery.title")}
      mobileHeader={mobileHeader}
      subtitle={
        keyword ? (
          t("discovery.searchResultFor", { keyword })
        ) : (
          <div className="flex items-center gap-1">
            <span className="truncate">{[label(selected), count != null ? t("discovery.total", { count }) : null].filter(Boolean).join(" · ")}</span>
            {season.query.data?.fetchedAt != null && <span aria-hidden>·</span>}
            <FreshnessHint inline freshness={season.freshness} fetchedAt={season.query.data?.fetchedAt} busy={season.busy} onRefresh={season.refreshNow} />
          </div>
        )
      }
      actions={<SearchInput value={keyword} onChange={setKeyword} placeholder={t("discovery.searchPlaceholder")} className="w-80 mobile:w-full" />}
      onRefresh={onRefresh}
    >
      {keyword ? <SearchResults keyword={keyword} /> : <SeasonBrowser selected={selected} onSelect={setSelected} season={season} />}
      {mobile && (
        <OlderSeasonSheet
          open={olderOpen}
          onOpenChange={setOlderOpen}
          selected={selected}
          onSelect={(s) => {
            setSelected(s);
            setOlderOpen(false);
            if (keyword) setKeyword("");
          }}
        />
      )}
    </Page>
  );
}

const seasonNames = ["", "winter", "spring", "summer", "autumn"] as const;

function useSeasonLabel() {
  const { t } = useTranslation();
  return (s: SeasonKey) => t("discovery.seasonLabel", { year: s.year, season: t(`discovery.${seasonNames[s.season]}`) });
}

function SeasonBrowser({ selected, onSelect, season }: { selected: SeasonKey; onSelect: (s: SeasonKey) => void; season: ReturnType<typeof useCacheFirst<AnimeSummary[]>> }) {
  const { t } = useTranslation();
  const followed = useFollowedIds();
  const airing = useAiringIds();
  const recent = useMemo(() => recentSeasons(4), []);
  const label = useSeasonLabel();

  // 「更早」下拉：往前 5 年
  const older = useMemo(() => recentSeasons(24).slice(4), []);
  const isRecent = recent.some((s) => seasonKey(s) === seasonKey(selected));

  const { query, progress } = season;
  const count = query.data?.data.length;
  // 第一次获取这一季时，后端每取到一页就把已有的部分（按热度排好）放在进度里，先显示出来
  const partial = query.isPending ? (progress?.preview ?? []) : [];
  const items = query.data?.data ?? partial;

  const mobile = useIsMobile();
  const olderSelect = (
    <Select
      aria-label={t("discovery.olderSeasons")}
      className="min-w-32 mobile:h-9 mobile:min-w-0 mobile:rounded-full mobile:text-sm"
      value={isRecent ? "" : seasonKey(selected)}
      placeholder={t("discovery.olderSeasons")}
      onChange={(v) => {
        const found = older.find((s) => seasonKey(s) === v);
        if (found) onSelect(found);
      }}
      options={older.map((s) => ({ value: seasonKey(s), label: label(s) }))}
    />
  );

  return (
    <div className="flex flex-1 flex-col">
      {mobile ? null : (
        <div className="mb-6 flex flex-wrap items-center gap-3">
          <Segmented
            aria-label={t("discovery.season")}
            value={isRecent ? seasonKey(selected) : ""}
            onChange={(v) => {
              const found = recent.find((s) => seasonKey(s) === v);
              if (found) onSelect(found);
            }}
            options={recent.map((s, i) => ({ value: seasonKey(s), label: i === 0 ? t("discovery.currentSeason") : label(s) }))}
          />
          {olderSelect}
        </div>
      )}
      {query.isError ? (
        <ErrorState title={t("discovery.loadFailed")} message={query.error.message} onRetry={() => void query.refetch()} />
      ) : query.isPending && partial.length === 0 ? (
        <ListLoading name={label(selected)} progress={progress} />
      ) : items.length === 0 ? (
        <EmptyState icon={Sparkles} title={t("discovery.seasonEmpty")} />
      ) : (
        <>
          {/* 先显示已取到的部分；列表保持在同一位置，取完后卡片原地重排，封面不会重新加载 */}
          {query.isPending && <ListLoadingBar name={label(selected)} progress={progress} />}
          {mobile && (
            <>
              {!query.isPending && <HeroCarousel items={items.slice(0, 5)} followed={followed} />}
              <div className="mt-3 mb-2.5 flex items-center justify-between gap-2 px-1">
                <h2 className="shrink-0 text-[17px] font-bold">{[label(selected), count != null ? t("discovery.total", { count }) : null].filter(Boolean).join(" · ")}</h2>
                {season.query.data?.fetchedAt != null && (
                  <span className="min-w-0 truncate text-xs text-fg-subtle">
                    <FreshnessHint inline freshness={season.freshness} fetchedAt={season.query.data.fetchedAt} busy={season.busy} onRefresh={season.refreshNow} />
                  </span>
                )}
              </div>
            </>
          )}
          <AnimeGrid>
            {items.map((a) => (
              <AnimeCard key={a.id} anime={a} followed={followed.has(a.id)} airing={airing.has(a.id)} />
            ))}
          </AnimeGrid>
        </>
      )}
    </div>
  );
}

function SearchResults({ keyword }: { keyword: string }) {
  const { t } = useTranslation();
  const followed = useFollowedIds();
  const airing = useAiringIds();
  const query = useInfiniteQuery<PageOf<AnimeSummary>, AppError>({
    queryKey: queryKeys.search(keyword),
    queryFn: ({ pageParam }) => ipc.searchAnime(keyword, pageParam as number),
    initialPageParam: 0,
    getNextPageParam: (last) => last.nextOffset ?? undefined,
  });
  // 手机：列表尾部进入视野（提前 600px）时自动加载下一页；失败后停住，等用户点重试
  const mobile = useIsMobile();
  const sentinel = useRef<HTMLDivElement>(null);
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = query;
  useEffect(() => {
    const el = sentinel.current;
    if (!mobile || !el || !hasNextPage || isFetchNextPageError) return;
    const io = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting) && !isFetchingNextPage) void fetchNextPage();
    }, { rootMargin: "0px 0px 600px 0px" });
    io.observe(el);
    return () => io.disconnect();
  }, [mobile, hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage]);

  if (query.isPending) return <AnimeGridSkeleton />;
  // 只有首页失败才整页报错；加载更多失败时保留已加载的结果，在列表尾部提示并重试那一页
  if (query.isError && !query.data) return <ErrorState title={t("discovery.searchFailed")} message={query.error.message} onRetry={() => void query.refetch()} />;
  const items = query.data.pages.flatMap((p) => p.items);
  const moreFailed = query.isFetchNextPageError;
  // 隐藏网络动画时，前几页可能全被过滤掉但后面还有结果：仍显示「加载更多」
  if (items.length === 0 && !query.hasNextPage) return <EmptyState illustration="search" title={t("discovery.noResult")} description={t("discovery.noResultDesc")} />;

  return (
    <div className="flex flex-col gap-8 mobile:gap-5">
      {items.length > 0 && mobile ? (
        <div className="flex flex-col gap-2">
          <p className="px-1 text-sm text-fg-muted">{t("discovery.found", { count: items.length })}</p>
          {items.map((a) => (
            <SearchRow key={a.id} anime={a} keyword={keyword} followed={followed.has(a.id)} />
          ))}
        </div>
      ) : items.length > 0 ? (
        <AnimeGrid>
          {items.map((a) => (
            <AnimeCard key={a.id} anime={a} followed={followed.has(a.id)} airing={airing.has(a.id)} />
          ))}
        </AnimeGrid>
      ) : (
        <p className="text-center text-[13px] text-fg-muted">{t("discovery.noResultYet")}</p>
      )}
      {query.hasNextPage && (
        <div ref={sentinel} className="flex items-center justify-center gap-3 mobile:flex-col">
          {moreFailed && (
            <span role="alert" className="text-[13px] text-danger mobile:text-sm" title={query.error?.message}>
              {t("discovery.loadMoreFailed")}
            </span>
          )}
          <Button variant="outline" className="mobile:h-11 mobile:w-full" loading={query.isFetchingNextPage} onClick={() => void query.fetchNextPage()}>
            {moreFailed ? t("common.retry") : t("discovery.loadMore")}
          </Button>
        </div>
      )}
    </div>
  );
}

/** 手机：头图轮播，本季热度前 5；横滑吸附，下方小圆点指示当前页 */
function HeroCarousel({ items, followed }: { items: AnimeSummary[]; followed: Set<number> }) {
  const { t } = useTranslation();
  const [index, setIndex] = useState(0);
  if (items.length === 0) return null;
  return (
    <div className="relative">
      <div
        className="no-scrollbar flex snap-x snap-mandatory overflow-x-auto rounded-xl"
        onScroll={(e) => {
          const el = e.currentTarget;
          setIndex(Math.round(el.scrollLeft / Math.max(1, el.clientWidth)));
        }}
      >
        {items.map((a, i) => (
          <Link key={a.id} to={`/anime/${a.id}`} className="relative flex h-[176px] w-full shrink-0 snap-center items-end gap-3 overflow-hidden p-3.5 text-white" aria-label={displayName(a)}>
            {a.cover && <img src={a.cover} alt="" aria-hidden className="absolute -inset-5 size-[calc(100%+40px)] max-w-none object-cover blur-xl saturate-150" />}
            <span aria-hidden className="absolute inset-0 bg-gradient-to-b from-black/10 to-black/55" />
            <Cover src={a.cover} alt="" className="relative h-[130px] w-[92px] shrink-0 rounded-lg shadow-pop" />
            <span className="relative flex min-w-0 flex-1 flex-col gap-1 pb-0.5">
              <span className="text-xs opacity-90">{t("discovery.heroRank", { n: i + 1 })}</span>
              <b className="line-clamp-2 text-[19px] leading-tight">{displayName(a)}</b>
              <span className="flex items-center gap-1 text-xs opacity-85">
                {a.score != null && (
                  <>
                    <Star className="size-3 fill-current" />
                    {a.score.toFixed(1)}
                  </>
                )}
                {a.eps ? <span>{(a.score != null ? " · " : "") + t("anime.eps", { count: a.eps })}</span> : null}
              </span>
              <FollowButton anime={a} followed={followed.has(a.id)} size="sm" variant="secondary" className="mt-1 h-10 self-start rounded-full bg-white px-3 text-accent hover:bg-white disabled:opacity-100" />
            </span>
          </Link>
        ))}
      </div>
      {items.length > 1 && (
        <div aria-hidden className="pointer-events-none absolute right-3 bottom-2.5 flex gap-1">
          {items.map((a, i) => (
            <span key={a.id} className={cn("h-[5px] rounded-full transition-all", i === index ? "w-3 bg-white" : "w-[5px] bg-white/50")} />
          ))}
        </div>
      )}
    </div>
  );
}

/** 手机：更早的季度。先选年份，再选季度，选中即关闭 */
function OlderSeasonSheet({ open, onOpenChange, selected, onSelect }: { open: boolean; onOpenChange: (v: boolean) => void; selected: SeasonKey; onSelect: (s: SeasonKey) => void }) {
  const { t } = useTranslation();
  const label = useSeasonLabel();
  const older = useMemo(() => recentSeasons(24).slice(4), []);
  const years = useMemo(() => [...new Set(older.map((s) => s.year))], [older]);
  const [year, setYear] = useState(() => (years.includes(selected.year) ? selected.year : years[0]!));
  useEffect(() => {
    if (open && years.includes(selected.year)) setYear(selected.year);
  }, [open, selected.year, years]);
  return (
    <Sheet open={open} onOpenChange={onOpenChange} title={t("discovery.olderSeasons")}>
      <div className="no-scrollbar -mx-1 mb-1 flex gap-1.5 overflow-x-auto px-1">
        {years.map((y) => (
          <button
            key={y}
            type="button"
            onClick={() => setYear(y)}
            className={cn("h-9 shrink-0 rounded-md px-3.5 text-sm tabular-nums", y === year ? "bg-accent-soft font-semibold text-accent" : "text-fg-muted active:bg-surface-3")}
          >
            {y}
          </button>
        ))}
      </div>
      <div className="flex flex-col">
        {older
          .filter((s) => s.year === year)
          .map((s) => {
            const on = seasonKey(s) === seasonKey(selected);
            return (
              <SheetItem key={seasonKey(s)} onSelect={() => onSelect(s)} hint={on ? <Check className="size-5 text-accent" /> : undefined}>
                <span className={cn(on && "font-semibold text-accent")}>{label(s)}</span>
              </SheetItem>
            );
          })}
      </div>
    </Sheet>
  );
}

/** 手机搜索结果的一行：封面 + 标题（命中词高亮）+ 类型年月话数 + 评分，行尾追番 */
function SearchRow({ anime, keyword, followed }: { anime: AnimeSummary; keyword: string; followed: boolean }) {
  const { t } = useTranslation();
  const title = displayName(anime);
  const at = keyword ? title.toLowerCase().indexOf(keyword.toLowerCase()) : -1;
  const [y, m] = (anime.airDate ?? "").split("-");
  const meta = [anime.platform, y && m ? t("discovery.yearMonth", { year: y, month: Number(m) }) : null, anime.eps ? t("anime.eps", { count: anime.eps }) : null].filter(Boolean).join(" · ");
  return (
    <Link to={`/anime/${anime.id}`} className="flex items-center gap-3 rounded-xl bg-surface-2 p-2.5 active:bg-surface-3">
      <Cover src={anime.cover} alt="" className="h-[88px] w-[66px] shrink-0 rounded-md" />
      <span className="flex min-w-0 flex-1 flex-col gap-1">
        <b className="line-clamp-2 text-[15px] leading-snug font-semibold">
          {at >= 0 ? (
            <>
              {title.slice(0, at)}
              <span className="text-accent">{title.slice(at, at + keyword.length)}</span>
              {title.slice(at + keyword.length)}
            </>
          ) : (
            title
          )}
        </b>
        {meta && <span className="truncate text-xs text-fg-subtle">{meta}</span>}
        {anime.score != null && (
          <span className="flex items-center gap-0.5 text-xs text-fg-subtle">
            <Star className="size-3" />
            {anime.score.toFixed(1)}
          </span>
        )}
      </span>
      <FollowButton anime={anime} followed={followed} size="sm" className="h-8 shrink-0 rounded-full px-3" />
    </Link>
  );
}
