import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Page } from "@/components/page";
import { AnimeCard, AnimeGrid } from "@/components/anime/anime-card";
import { EmptyState } from "@/components/feedback/empty-state";
import { ErrorState } from "@/components/feedback/error-state";
import { FreshnessHint } from "@/components/feedback/freshness-hint";
import { ListLoading } from "@/components/feedback/list-loading";
import { Segmented } from "@/components/ui/segmented";
import { Switch } from "@/components/ui/switch";
import { useCacheFirst } from "@/hooks/useCacheFirst";
import { useNow } from "@/hooks/useNow";
import { useFollowedIds } from "@/hooks/useSubscriptions";
import { ipc, progressKeys } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { AnimeSummary, CalendarDay } from "@/types/anime";
import { lateNightWeekday, slotOf, type Slot } from "@/lib/airing";
import { cn } from "@/lib/utils";

/** 今天（深夜口径：凌晨 5 点前仍算前一天，与时间表的分栏一致） */
const today = () => lateNightWeekday();

/**
 * 按星期分栏：有精确放送时刻的按本地时区的深夜口径归栏、栏内按时刻排序；
 * 没有时刻的沿用 Bangumi 的星期，排在有时刻的后面（保持热度顺序）
 */
function byWeekday(days: CalendarDay[]): Map<number, { anime: AnimeSummary; slot: Slot | null }[]> {
  const out = new Map<number, { anime: AnimeSummary; slot: Slot | null }[]>();
  for (const day of days) {
    for (const anime of day.items) {
      const slot = slotOf(anime);
      const weekday = slot?.weekday ?? day.weekday;
      out.set(weekday, [...(out.get(weekday) ?? []), { anime, slot }]);
    }
  }
  for (const list of out.values()) {
    // 稳定排序：没有时刻的保持原来的热度顺序
    list.sort((a, b) => (a.slot?.minutes ?? Infinity) - (b.slot?.minutes ?? Infinity));
  }
  return out;
}

export function SchedulePage() {
  const { t } = useTranslation();
  const followed = useFollowedIds();
  const [weekday, setWeekday] = useState(today);
  const [onlyFollowed, setOnlyFollowed] = useState(false);
  const { query, freshness, busy, progress, refreshNow } = useCacheFirst<CalendarDay[]>(queryKeys.calendar, progressKeys.calendar, ipc.getCalendar);

  const now = useNow();
  const grouped = useMemo(() => byWeekday(query.data?.data ?? []), [query.data]);
  // 今天已经播出的标「已更新」
  const slotLabel = (slot: Slot | null) =>
    slot && weekday === today() && slot.at.getTime() <= now.getTime() ? t("schedule.aired", { time: slot.label }) : slot?.label;
  const items = useMemo(() => {
    const day = grouped.get(weekday) ?? [];
    return onlyFollowed ? day.filter((i) => followed.has(i.anime.id)) : day;
  }, [grouped, weekday, onlyFollowed, followed]);

  return (
    <Page
      title={t("pages.schedule.title")}
      subtitle={t("pages.schedule.subtitle")}
      actions={
        <label className="flex cursor-pointer items-center gap-2.5 text-[13px] text-fg-muted">
          {t("schedule.onlyFollowed")}
          <Switch checked={onlyFollowed} onCheckedChange={setOnlyFollowed} />
        </label>
      }
    >
      <div className="mb-6 flex items-center gap-4">
        <Segmented
          aria-label={t("pages.schedule.title")}
          value={String(weekday)}
          onChange={(v) => setWeekday(Number(v))}
          options={[1, 2, 3, 4, 5, 6, 7].map((w) => ({
            value: String(w),
            label: w === today() ? t("schedule.today") : t(`schedule.weekday.${w}` as "schedule.weekday.1"),
          }))}
        />
        <FreshnessHint className="ml-auto" freshness={freshness} fetchedAt={query.data?.fetchedAt} busy={busy} onRefresh={refreshNow} />
      </div>
      {query.isPending ? (
        <ListLoading name={t("freshness.calendarName")} progress={progress} count={8} />
      ) : query.isError ? (
        <ErrorState title={t("discovery.loadFailed")} message={query.error.message} onRetry={() => void query.refetch()} />
      ) : items.length === 0 ? (
        <EmptyState illustration="schedule" title={onlyFollowed ? t("schedule.noneFollowed") : t("schedule.none")} />
      ) : (
        <div className={cn("animate-fade-in")} key={`${weekday}-${onlyFollowed}`}>
          <AnimeGrid>
            {items.map(({ anime, slot }) => (
              <AnimeCard key={anime.id} anime={anime} followed={followed.has(anime.id)} airing slot={slotLabel(slot)} />
            ))}
          </AnimeGrid>
        </div>
      )}
    </Page>
  );
}
