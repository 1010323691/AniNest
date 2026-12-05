import { useMemo, useRef, useState } from "react";
import { Compass, Download, Heart, RefreshCw, Upload } from "lucide-react";
import { Link } from "react-router";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Page } from "@/components/page";
import { AnimeCard, AnimeGrid, AnimeGridSkeleton } from "@/components/anime/anime-card";
import { EmptyState } from "@/components/feedback/empty-state";
import { ErrorState } from "@/components/feedback/error-state";
import { Button } from "@/components/ui/button";
import { Chip } from "@/components/ui/chip";
import { SearchInput } from "@/components/ui/search-input";
import { Select } from "@/components/ui/select";
import { useSubscriptions } from "@/hooks/useSubscriptions";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import { displayName, isCompleted, type Subscription } from "@/types/anime";

type Filter = "all" | "airing" | "completed" | "missing" | "error" | "archived";
type Sort = "updated" | "added" | "name";

const FILTERS: readonly Filter[] = ["all", "airing", "completed", "missing", "error", "archived"];

function matches(s: Subscription, filter: Filter): boolean {
  const archived = s.archivedAt != null;
  switch (filter) {
    case "archived":
      return archived;
    case "all":
      return !archived;
    case "airing":
      return !archived && !isCompleted(s.anime);
    case "completed":
      return !archived && isCompleted(s.anime);
    case "missing":
      return s.missingEpisodes.length > 0;
    case "error":
      return !!s.lastError;
  }
}

/** 最近一次有动静的时间：最新选到的资源无法直接得到，用上次检查时间近似，未检查过的按追番时间 */
const updatedAt = (s: Subscription) => s.lastCheckedAt ?? s.createdAt;

export function SubscriptionPage() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const query = useSubscriptions();
  const [filter, setFilter] = useState<Filter>("all");
  const [sort, setSort] = useState<Sort>("updated");
  const [search, setSearch] = useState("");
  const [refreshing, setRefreshing] = useState(false);
  const [busy, setBusy] = useState(false);
  const fileInput = useRef<HTMLInputElement>(null);

  const counts = useMemo(() => Object.fromEntries(FILTERS.map((f) => [f, (query.data ?? []).filter((s) => matches(s, f)).length])) as Record<Filter, number>, [query.data]);

  const list = useMemo(() => {
    const q = search.toLowerCase();
    const out = (query.data ?? [])
      .filter((s) => matches(s, filter))
      .filter((s) => !q || [s.anime.nameCn, s.anime.name, s.keyword].some((n) => n.toLowerCase().includes(q)));
    const byName = (a: Subscription, b: Subscription) => displayName(a.anime).localeCompare(displayName(b.anime));
    return out.sort((a, b) =>
      sort === "name" ? byName(a, b) : sort === "added" ? b.createdAt.localeCompare(a.createdAt) : updatedAt(b).localeCompare(updatedAt(a)) || byName(a, b),
    );
  }, [query.data, filter, sort, search]);

  const refreshAll = async () => {
    setRefreshing(true);
    try {
      await ipc.refreshAllSubscriptions();
      toast.info(t("subscription.refreshStarted"));
    } catch (e) {
      toast.error(t("follow.refreshFailed"), (e as { message: string }).message);
    } finally {
      window.setTimeout(() => setRefreshing(false), 1500);
    }
  };

  const exportAll = async () => {
    setBusy(true);
    try {
      const data = await ipc.exportSubscriptions();
      const date = new Date().toISOString().slice(0, 10);
      if (await ipc.saveTextFile(t("subscription.export"), `aninest-subscriptions-${date}.json`, JSON.stringify(data, null, 2))) {
        toast.success(t("subscription.exported", { count: query.data?.length ?? 0 }));
      }
    } catch (e) {
      toast.error(t("subscription.exportFailed"), (e as { message: string }).message);
    } finally {
      setBusy(false);
    }
  };

  const importFile = async (file: File) => {
    setBusy(true);
    try {
      let data: unknown;
      try {
        data = JSON.parse(await file.text());
      } catch {
        throw { message: t("subscription.importInvalid") };
      }
      const report = await ipc.importSubscriptions(data);
      void qc.invalidateQueries({ queryKey: queryKeys.subscriptions });
      const summary = t("subscription.importedDesc", { added: report.added, skipped: report.skipped, failed: report.failed.length });
      if (report.failed.length) toast.error(t("subscription.imported"), `${summary}\n${report.failed.slice(0, 5).join("\n")}`);
      else toast.success(t("subscription.imported"), summary);
    } catch (e) {
      toast.error(t("subscription.importFailed"), (e as { message: string }).message);
    } finally {
      setBusy(false);
    }
  };

  /** 卡片副标题：状态优先（暂停、出错、缺集），否则「已下 / 已播 / 共」与未看集数 */
  const meta = (s: Subscription) => {
    if (s.archivedAt) return t("follow.archived");
    if (s.status === "paused") return t("follow.paused");
    if (s.lastError) return t("subscription.hasError");
    if (s.missingEpisodes.length) return t("subscription.missingCount", { count: s.missingEpisodes.length });
    const have = s.downloadedEpisodes.length;
    if (have === 0 && s.selectedEpisodes.length === 0) return isCompleted(s.anime) ? t("subscription.finished") : t("subscription.searching");
    const progress = [String(have), s.airedEpisodes != null && s.airedEpisodes !== s.anime.eps ? String(s.airedEpisodes) : null, s.anime.eps ? String(s.anime.eps) : null]
      .filter(Boolean)
      .join(" / ");
    const unwatched = Math.max(have - s.watchedCount, 0);
    return [t("subscription.progress", { progress }), unwatched > 0 ? t("subscription.unwatched", { count: unwatched }) : null].filter(Boolean).join(" · ");
  };

  const hasAny = (query.data?.length ?? 0) > 0;

  return (
    <Page
      title={t("pages.subscription.title")}
      subtitle={hasAny ? t("subscription.count", { count: query.data?.length ?? 0 }) : t("pages.subscription.subtitle")}
      actions={
        <div className="flex gap-2">
          <input
            ref={fileInput}
            type="file"
            accept="application/json,.json"
            className="hidden"
            onChange={(e) => {
              const file = e.target.files?.[0];
              e.target.value = "";
              if (file) void importFile(file);
            }}
          />
          <Button variant="ghost" disabled={busy} onClick={() => fileInput.current?.click()}>
            <Upload />
            {t("subscription.import")}
          </Button>
          {hasAny && (
            <>
              <Button variant="ghost" disabled={busy} onClick={() => void exportAll()}>
                <Download />
                {t("subscription.export")}
              </Button>
              <Button variant="outline" onClick={() => void refreshAll()} disabled={refreshing}>
                <RefreshCw className={refreshing ? "animate-spin" : undefined} />
                {t("subscription.refreshAll")}
              </Button>
            </>
          )}
        </div>
      }
    >
      {query.isPending ? (
        <AnimeGridSkeleton count={6} />
      ) : query.isError ? (
        <ErrorState message={query.error.message} onRetry={() => void query.refetch()} />
      ) : !hasAny ? (
        <EmptyState
          illustration="subscription"
          title={t("pages.subscription.emptyTitle")}
          description={t("pages.subscription.emptyDesc")}
          action={
            <Button variant="primary" asChild>
              <Link to="/discovery">
                <Compass />
                {t("pages.subscription.emptyAction")}
              </Link>
            </Button>
          }
        />
      ) : (
        <>
          <div className="mb-6 flex flex-wrap items-center gap-2">
            {FILTERS.filter((f) => f === "all" || f === "airing" || f === "completed" || counts[f] > 0).map((f) => (
              <Chip key={f} active={filter === f} onClick={() => setFilter(f)}>
                {t(`subscription.filter.${f}`)}
                {(f === "missing" || f === "error") && ` ${counts[f]}`}
              </Chip>
            ))}
            <div className="ml-auto flex items-center gap-2">
              <SearchInput className="w-52" value={search} onChange={setSearch} placeholder={t("subscription.search")} />
              <Select
                aria-label={t("subscription.sort.label")}
                className="min-w-32"
                value={sort}
                onChange={setSort}
                options={(["updated", "added", "name"] as const).map((v) => ({ value: v, label: t(`subscription.sort.${v}`) }))}
              />
            </div>
          </div>
          {list.length === 0 ? (
            <EmptyState icon={Heart} title={t("subscription.filterEmpty")} />
          ) : (
            <AnimeGrid>
              {list.map((s) => (
                <div key={s.id} className={s.status === "paused" ? "opacity-60 transition-opacity hover:opacity-100" : undefined}>
                  <AnimeCard anime={s.anime} followed meta={meta(s)} />
                </div>
              ))}
            </AnimeGrid>
          )}
        </>
      )}
    </Page>
  );
}
