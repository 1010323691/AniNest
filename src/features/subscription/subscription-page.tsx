import { useMemo, useState } from "react";
import { Compass, Heart, RefreshCw } from "lucide-react";
import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import { Page } from "@/components/page";
import { AnimeCard, AnimeGrid, AnimeGridSkeleton } from "@/components/anime/anime-card";
import { EmptyState } from "@/components/feedback/empty-state";
import { ErrorState } from "@/components/feedback/error-state";
import { Button } from "@/components/ui/button";
import { Chip } from "@/components/ui/chip";
import { useSubscriptions } from "@/hooks/useSubscriptions";
import { ipc } from "@/services/ipc";
import { toast } from "@/stores/toast";
import { isCompleted, type Subscription } from "@/types/anime";

type Filter = "all" | "airing" | "completed";

export function SubscriptionPage() {
  const { t } = useTranslation();
  const query = useSubscriptions();
  const [filter, setFilter] = useState<Filter>("all");
  const [refreshing, setRefreshing] = useState(false);

  const list = useMemo(
    () => (query.data ?? []).filter((s) => filter === "all" || (filter === "completed") === isCompleted(s.anime)),
    [query.data, filter],
  );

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

  const meta = (s: Subscription) => {
    const found = s.selectedEpisodes.length;
    const state =
      s.status === "paused"
        ? t("follow.paused")
        : s.lastError
          ? t("subscription.hasError")
          : found > 0
            ? t("subscription.foundEpisodes", { count: found })
            : isCompleted(s.anime)
              ? t("subscription.finished")
              : t("subscription.searching");
    return state;
  };

  const hasAny = (query.data?.length ?? 0) > 0;

  return (
    <Page
      title={t("pages.subscription.title")}
      subtitle={hasAny ? t("subscription.count", { count: query.data?.length ?? 0 }) : t("pages.subscription.subtitle")}
      actions={
        hasAny && (
          <Button variant="outline" onClick={() => void refreshAll()} disabled={refreshing}>
            <RefreshCw className={refreshing ? "animate-spin" : undefined} />
            {t("subscription.refreshAll")}
          </Button>
        )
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
          <div className="mb-6 flex gap-2">
            {(["all", "airing", "completed"] as const).map((f) => (
              <Chip key={f} active={filter === f} onClick={() => setFilter(f)}>
                {t(`subscription.filter.${f}`)}
              </Chip>
            ))}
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
