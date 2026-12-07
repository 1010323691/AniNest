import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { Sparkles } from "lucide-react";
import { useSearchParams } from "react-router";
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
import { ChipScroller } from "@/components/ui/chip-scroller";
import { useIsMobile } from "@/hooks/useMedia";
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

  return (
    <Page
      title={t("pages.discovery.title")}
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
      {mobile ? (
        // 手机：季度改为横滑 Chip，「更早」放在行尾
        <ChipScroller
          aria-label={t("discovery.season")}
          className="mb-4"
          value={isRecent ? seasonKey(selected) : ""}
          onChange={(v) => {
            const found = recent.find((s) => seasonKey(s) === v);
            if (found) onSelect(found);
          }}
          options={recent.map((s, i) => ({ value: seasonKey(s), label: i === 0 ? t("discovery.currentSeason") : label(s) }))}
          trailing={olderSelect}
        />
      ) : (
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
      {items.length > 0 ? (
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
