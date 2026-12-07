import { useMemo, useState, type MouseEvent } from "react";
import { ChevronRight, Heart, Star } from "lucide-react";
import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import { Page } from "@/components/page";
import { Cover } from "@/components/anime/cover";
import { EmptyState } from "@/components/feedback/empty-state";
import { ErrorState } from "@/components/feedback/error-state";
import { FreshnessHint } from "@/components/feedback/freshness-hint";
import { ListLoading } from "@/components/feedback/list-loading";
import { Switch } from "@/components/ui/switch";
import { Sheet } from "@/components/ui/sheet";
import { MobileTopBar } from "@/components/mobile/top-bar";
import { TextTabs } from "@/components/mobile/text-tabs";
import { PickGroupDialog } from "@/components/anime/pick-group-dialog";
import { useSettings } from "@/hooks/useSettings";
import { useSubscribe } from "@/hooks/useSubscriptions";
import { useIsMobile } from "@/hooks/useMedia";
import { useCacheFirst } from "@/hooks/useCacheFirst";
import { useNow } from "@/hooks/useNow";
import { useFollowedIds } from "@/hooks/useSubscriptions";
import { ipc, progressKeys } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { displayName, titleSeason, weeklyCount, type AnimeSummary, type CalendarDay } from "@/types/anime";
import { lateNightWeekday, slotOf, type Slot } from "@/lib/airing";
import { cn } from "@/lib/utils";

/** 今天（深夜口径：凌晨 5 点前仍算前一天，与时间表的分栏一致） */
const today = () => lateNightWeekday();

const DAY_MS = 86_400_000;
const LATE_NIGHT_MS = 5 * 3600_000;

interface Item {
  anime: AnimeSummary;
  slot: Slot | null;
}

/**
 * 按星期分栏：有精确放送时刻的按本地时区的深夜口径归栏、栏内按时刻排序；
 * 没有时刻的沿用 Bangumi 的星期，排在有时刻的后面（保持热度顺序）
 */
function byWeekday(days: CalendarDay[], now: Date): Map<number, Item[]> {
  const out = new Map<number, Item[]>();
  for (const day of days) {
    for (const anime of day.items) {
      const raw = slotOf(anime, now);
      // slotOf 取离现在最近的一次放送；这里换成页面这一周（深夜口径周一到周日）里的那一次，「已更新」与集数才对得上日期
      const slot = raw && { ...raw, at: inWeek(raw.at, now) };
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

/** 本周（深夜口径）第 `weekday` 天的日期 */
function dateOf(weekday: number, now: Date): Date {
  const base = new Date(now.getTime() - LATE_NIGHT_MS);
  return new Date(base.getTime() + (weekday - lateNightWeekday(now)) * DAY_MS);
}

const WEEK_MS = 7 * DAY_MS;

/** 把放送时刻按整周平移到本周（深夜口径周一 5:00 起的七天）之内 */
function inWeek(at: Date, now: Date): Date {
  const monday = dateOf(1, now);
  const start = new Date(monday.getFullYear(), monday.getMonth(), monday.getDate()).getTime() + LATE_NIGHT_MS;
  let t = at.getTime();
  while (t < start) t += WEEK_MS;
  while (t >= start + WEEK_MS) t -= WEEK_MS;
  return new Date(t);
}

/** 这一次放送是第几集；超过总集数（推算有误）时不写 */
function episodeAt(item: Item): number | null {
  if (!item.slot || !item.anime.airing) return null;
  const n = weeklyCount(item.anime.airing.start, item.slot.at);
  return n > 0 && (!item.anime.eps || n <= item.anime.eps) ? n : null;
}

export function SchedulePage() {
  const { t, i18n } = useTranslation();
  const followed = useFollowedIds();
  const [weekday, setWeekday] = useState(today);
  const [onlyFollowed, setOnlyFollowed] = useState(false);
  const { query, freshness, busy, progress, refreshNow } = useCacheFirst<CalendarDay[]>(queryKeys.calendar, progressKeys.calendar, ipc.getCalendar);

  const now = useNow();
  const grouped = useMemo(() => byWeekday(query.data?.data ?? [], now), [query.data, now]);
  const pick = (list: Item[]) => (onlyFollowed ? list.filter((i) => followed.has(i.anime.id)) : list);
  const items = pick(grouped.get(weekday) ?? []);
  const followedAll = useMemo(() => [...grouped.values()].flat().filter((i) => followed.has(i.anime.id)), [grouped, followed]);

  const dayFmt = new Intl.DateTimeFormat(i18n.language, { month: "numeric", day: "numeric" });
  const rangeFmt = new Intl.DateTimeFormat(i18n.language, { month: "long", day: "numeric" });
  const weekName = (w: number) => t(`schedule.weekday.${w}` as "schedule.weekday.1");
  const mobile = useIsMobile();
  const onRefresh = () =>
    new Promise<void>((resolve) => {
      refreshNow();
      window.setTimeout(resolve, 700);
    });
  const onlyFollowedSwitch = (
    <label className="flex h-10 cursor-pointer items-center gap-2.5 rounded-lg bg-surface-2 px-3.5 text-[13px] font-medium shadow-card mobile:h-11 mobile:flex-row-reverse mobile:bg-transparent mobile:px-2 mobile:text-sm mobile:font-normal mobile:text-fg-muted mobile:shadow-none">
      <Switch checked={onlyFollowed} onCheckedChange={setOnlyFollowed} />
      {t("schedule.onlyFollowed")}
      <span className="text-xs font-normal text-fg-subtle tabular-nums mobile:hidden">{t("schedule.count", { count: followedAll.length })}</span>
    </label>
  );

  return (
    <Page
      title={t("pages.schedule.title")}
      subtitle={
        <div className="flex items-center gap-1">
          <span className="truncate mobile:shrink-0">{`${rangeFmt.format(dateOf(1, now))} – ${rangeFmt.format(dateOf(7, now))}`}</span>
          {query.data?.fetchedAt != null && <span aria-hidden>·</span>}
          <FreshnessHint inline freshness={freshness} fetchedAt={query.data?.fetchedAt} busy={busy} onRefresh={refreshNow} />
        </div>
      }
      actions={mobile ? undefined : onlyFollowedSwitch}
      onRefresh={onRefresh}
      mobileHeader={
        <>
          <MobileTopBar title={t("pages.schedule.title")} actions={onlyFollowedSwitch} />
          {/* 手机：星期文字 Tab 等分一行，日期作小字；今天写「今天」 */}
          <TextTabs
            spread
            aria-label={t("pages.schedule.title")}
            value={String(weekday)}
            onChange={(v) => setWeekday(Number(v))}
            options={[1, 2, 3, 4, 5, 6, 7].map((w) => ({ value: String(w), label: w === today() ? t("schedule.today") : weekName(w), sub: dayFmt.format(dateOf(w, now)) }))}
          />
        </>
      }
    >
      {/* 手机：标题区换成吸顶头部，这里补上本周日期范围与数据新鲜度 */}
      {mobile && (
        <div className="mb-2.5 flex items-center gap-1 px-1 text-xs text-fg-muted">
          <span className="shrink-0">{`${rangeFmt.format(dateOf(1, now))} – ${rangeFmt.format(dateOf(7, now))}`}</span>
          {query.data?.fetchedAt != null && <span aria-hidden>·</span>}
          <FreshnessHint inline freshness={freshness} fetchedAt={query.data?.fetchedAt} busy={busy} onRefresh={refreshNow} />
        </div>
      )}
      {!mobile && (
      <div
        role="tablist"
        aria-label={t("pages.schedule.title")}
        className="mb-6 grid grid-cols-7 gap-2 mobile:no-scrollbar mobile:-mx-4 mobile:mb-3 mobile:flex mobile:gap-1 mobile:overflow-x-auto mobile:px-4"
      >
        {[1, 2, 3, 4, 5, 6, 7].map((w) => {
          const on = w === weekday;
          const n = pick(grouped.get(w) ?? []).length;
          return (
            <button
              key={w}
              role="tab"
              aria-selected={on}
              onClick={() => setWeekday(w)}
              className={cn(
                "relative flex cursor-pointer flex-col items-center gap-0.5 rounded-xl px-1 pt-2.5 pb-3 transition-colors",
                "mobile:min-w-[3.25rem] mobile:flex-1 mobile:shrink-0 mobile:gap-0 mobile:rounded-[10px] mobile:px-0.5 mobile:pt-1.5 mobile:pb-2",
                on ? "bg-accent text-accent-fg shadow-card" : "text-fg-muted hover:bg-surface-2 hover:text-fg touch:hover:bg-transparent",
                !on && w === today() && "mobile:ring-1 mobile:ring-accent/50",
              )}
            >
              <span className="text-[13px] font-semibold mobile:text-xs">{mobile && w === today() ? t("schedule.today") : weekName(w)}</span>
              <span className={cn("text-xl leading-tight font-bold tabular-nums mobile:text-lg", !on && "text-fg")}>{dayFmt.format(dateOf(w, now))}</span>
              <span className={cn("text-xs", on ? "text-accent-fg/85" : "text-fg-subtle mobile:text-fg-muted")}>{n ? t("schedule.count", { count: n }) : t("schedule.noneShort")}</span>
              {w === today() && (
                <span className={cn("absolute top-2 right-2 h-[18px] rounded-full px-1.5 text-[11px] leading-[18px] font-bold mobile:hidden", on ? "bg-white/25 text-accent-fg" : "bg-accent-soft text-accent")}>
                  {t("schedule.today")}
                </span>
              )}
            </button>
          );
        })}
      </div>
      )}
      {query.isPending ? (
        <ListLoading name={t("freshness.calendarName")} progress={progress} count={8} />
      ) : query.isError ? (
        <ErrorState title={t("discovery.loadFailed")} message={query.error.message} onRetry={() => void query.refetch()} />
      ) : (
        <div className="flex flex-wrap items-start gap-6 mobile:flex-col mobile:flex-nowrap mobile:items-stretch mobile:gap-3">
          {mobile && <MobileRail items={followedAll} now={now} weekName={weekName} />}
          <div className="min-w-0 flex-[999_1_560px] mobile:flex-none">
            {items.length === 0 ? (
              <EmptyState illustration="schedule" title={onlyFollowed ? t("schedule.noneFollowed") : t("schedule.none")} />
            ) : (
              <Timeline key={`${weekday}-${onlyFollowed}`} items={items} isToday={weekday === today()} now={now} followed={followed} weekName={weekName} mobile={mobile} />
            )}
            {mobile && onlyFollowed && followedAll.length > 0 && <p className="mt-3 text-center text-[13px] text-fg-muted">{t("schedule.weekTotal", { count: followedAll.length })}</p>}
          </div>
          {!mobile && <Rail items={followedAll} now={now} weekName={weekName} />}
        </div>
      )}
    </Page>
  );
}

/** 按放送时刻分组的时间线；今天在当前时刻处画一条「现在」线，已播的时刻变灰 */
function Timeline({ items, isToday, now, followed, weekName, mobile }: { items: Item[]; isToday: boolean; now: Date; followed: Set<number>; weekName: (w: number) => string; mobile?: boolean }) {
  const { t } = useTranslation();
  const groups: { label: string; at: Date | null; items: Item[] }[] = [];
  for (const i of items) {
    const label = i.slot?.label ?? t("schedule.noTime");
    const last = groups[groups.length - 1];
    if (last && last.label === label) last.items.push(i);
    else groups.push({ label, at: i.slot?.at ?? null, items: [i] });
  }
  const nowLabel = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
  // 「现在」线放在第一个还没播的时刻前；都播完了放在最后（未定时刻之前）
  const nowAt = isToday ? groups.findIndex((g) => !g.at || g.at.getTime() > now.getTime()) : -2;
  const nowIndex = nowAt === -1 ? groups.length : nowAt;
  const nextId = isToday ? items.find((i) => i.slot && i.slot.at.getTime() > now.getTime())?.anime.id : undefined;

  // 手机：「现在 HH:mm」+ 一条主色细线，横跨整行
  const nowLine = mobile ? (
    <li key="now" aria-label={t("schedule.now", { time: nowLabel })} className="flex items-center gap-2 py-1.5 text-xs font-semibold text-accent tabular-nums">
      <span aria-hidden className="size-[7px] shrink-0 rounded-full bg-accent" />
      {t("schedule.now", { time: nowLabel })}
      <span aria-hidden className="h-px flex-1 bg-accent/40" />
    </li>
  ) : (
    <li key="now" aria-label={t("schedule.now", { time: nowLabel })} className="flex h-9 items-center">
      <span className="w-[72px] shrink-0 text-[13px] font-bold text-accent tabular-nums mobile:w-12 mobile:text-xs">
        <span className="mobile:hidden">{t("schedule.now", { time: nowLabel })}</span>
        <span className="md:hidden">{nowLabel}</span>
      </span>
      <span aria-hidden className="ml-[11px] size-[11px] shrink-0 rounded-full bg-accent shadow-[0_0_0_4px_var(--color-accent-soft)] mobile:ml-[5px]" />
      <span aria-hidden className="h-0.5 flex-1 bg-accent/60" />
    </li>
  );

  return (
    <ol className="flex animate-fade-in flex-col">
      {groups.map((g, gi) => {
        const past = isToday && !!g.at && g.at.getTime() <= now.getTime();
        if (mobile)
          return [
            gi === nowIndex ? nowLine : null,
            <li key={g.label} className="flex gap-2.5 pb-3">
              <span className={cn("w-11 shrink-0 pt-3 text-[15px] font-semibold tabular-nums", past ? "text-fg-subtle" : "text-fg", !g.at && "text-xs text-fg-subtle")}>{g.label}</span>
              <div className="flex min-w-0 flex-1 flex-col gap-2">
                {g.items.map((i) => (
                  <MobileShowRow key={i.anime.id} item={i} now={now} next={i.anime.id === nextId} followed={followed.has(i.anime.id)} />
                ))}
              </div>
            </li>,
          ];
        return [
          gi === nowIndex ? nowLine : null,
          <li key={g.label} className="flex min-h-28 mobile:min-h-0">
            <span className={cn("w-[72px] shrink-0 pt-3 text-[15px] font-bold tabular-nums mobile:w-12 mobile:text-sm", past ? "text-fg-subtle" : "text-fg", !g.at && "text-[13px] font-semibold text-fg-subtle mobile:text-xs")}>{g.label}</span>
            <span aria-hidden className="relative w-[33px] shrink-0 mobile:w-5">
              <span className="absolute top-0 bottom-0 left-4 w-px bg-border mobile:left-2.5" />
              <span className={cn("absolute top-[17px] left-3 size-[9px] rounded-full border-2 mobile:left-1.5", past || !g.at ? "border-fg-subtle bg-fg-subtle" : "border-accent bg-surface-2")} />
            </span>
            <div className="grid min-w-0 flex-1 grid-cols-[repeat(auto-fill,minmax(260px,1fr))] content-start gap-3 pb-4 mobile:grid-cols-1 mobile:gap-2 mobile:pb-3">
              {g.items.map((i) => (
                <ShowCard key={i.anime.id} item={i} past={past} next={i.anime.id === nextId} followed={followed.has(i.anime.id)} isToday={isToday} weekName={weekName} />
              ))}
            </div>
          </li>,
        ];
      })}
      {isToday && nowIndex === groups.length && nowLine}
    </ol>
  );
}

/** 手机：时间轴里的一行（封面 + 标题 + 集数与倒计时 + 状态标签），行尾爱心直接追番 */
function MobileShowRow({ item, now, next, followed }: { item: Item; now: Date; next: boolean; followed: boolean }) {
  const { t } = useTranslation();
  const { anime, slot } = item;
  const n = episodeAt(item);
  const aired = !!slot && slot.at.getTime() <= now.getTime();
  const left = slot ? slot.at.getTime() - now.getTime() : 0;
  // 今天还没播的显示还有多久（24 小时内）
  const countdown =
    slot && !aired && left < DAY_MS
      ? left < 3600_000
        ? t("schedule.inMinutes", { m: Math.max(1, Math.round(left / 60_000)) })
        : t("schedule.inHours", { h: Math.floor(left / 3600_000), m: Math.floor((left % 3600_000) / 60_000) })
      : null;
  const line = [n != null ? t("schedule.ep", { n }) : null, countdown].filter(Boolean).join(" · ");
  const kind = anime.platform && anime.platform.toUpperCase() !== "TV" ? anime.platform : null;
  return (
    <div className={cn("flex items-center gap-1 rounded-xl bg-surface-2 p-2 shadow-card", next && "ring-1 ring-accent/50")}>
      <Link to={`/anime/${anime.id}`} className="flex min-w-0 flex-1 items-center gap-3 active:opacity-80">
        <Cover src={anime.cover} alt="" className="h-[70px] w-[52px] shrink-0 rounded-md" />
        <span className="flex min-w-0 flex-1 flex-col gap-1">
          <span className="line-clamp-2 text-[15px] leading-snug font-semibold">{displayName(anime)}</span>
          {line && <span className="text-xs text-fg-muted tabular-nums">{line}</span>}
          <span className="flex flex-wrap gap-1">
            {aired && <Tag tone="success">{t("schedule.updated")}</Tag>}
            {next && !aired && <Tag tone="accent">{t("schedule.soon")}</Tag>}
            {n === 1 && <Tag tone="info">{t("schedule.premiere")}</Tag>}
            {kind && <Tag>{kind}</Tag>}
            {anime.score != null && (
              <span className="flex h-[18px] items-center gap-0.5 text-[11px] text-fg-muted tabular-nums">
                <Star className="size-3 fill-amber-400 text-amber-400" />
                {anime.score.toFixed(1)}
              </span>
            )}
          </span>
        </span>
      </Link>
      <FollowHeart anime={anime} followed={followed} />
    </div>
  );
}

function Tag({ tone, children }: { tone?: "success" | "accent" | "info"; children: React.ReactNode }) {
  return (
    <span
      className={cn(
        "flex h-[18px] items-center rounded px-1.5 text-[11px] font-medium whitespace-nowrap",
        tone === "success" ? "bg-success/12 text-success" : tone === "accent" ? "bg-accent-soft text-accent" : tone === "info" ? "bg-[#2f9bd9]/12 text-[#1f84c0]" : "bg-surface-3 text-fg-muted",
      )}
    >
      {children}
    </span>
  );
}

/** 行尾爱心：未追时点了直接追番（指定字幕组模式先选组）；已追为实心，不在这里取消 */
function FollowHeart({ anime, followed }: { anime: AnimeSummary; followed: boolean }) {
  const { t } = useTranslation();
  const subscribe = useSubscribe();
  const settings = useSettings();
  const [picking, setPicking] = useState(false);
  const pinned = settings.data?.subscription.selectionMode === "pinnedGroup";
  const onClick = (e: MouseEvent) => {
    e.preventDefault();
    if (followed) return;
    if (pinned) setPicking(true);
    else subscribe.mutate(anime);
  };
  return (
    <>
      <button
        type="button"
        aria-label={followed ? t("follow.following") : t("follow.follow")}
        aria-pressed={followed}
        disabled={subscribe.isPending}
        onClick={onClick}
        className={cn("flex size-11 shrink-0 items-center justify-center rounded-full", followed ? "text-accent" : "text-fg-subtle active:bg-surface-3", subscribe.isPending && "opacity-60")}
      >
        <Heart className={cn("size-5", followed && "fill-current")} />
      </button>
      {picking && <PickGroupDialog anime={anime} open={picking} onOpenChange={setPicking} />}
    </>
  );
}

function ShowCard({ item, past, next, followed, isToday, weekName }: { item: Item; past: boolean; next: boolean; followed: boolean; isToday: boolean; weekName: (w: number) => string }) {
  const { t } = useTranslation();
  const { anime, slot } = item;
  const title = displayName(anime);
  const n = episodeAt(item);
  const aired = !!slot && slot.at.getTime() <= Date.now();
  const kind = anime.platform && anime.platform.toUpperCase() !== "TV" ? anime.platform : t("anime.seasonNo", { n: titleSeason(anime) });
  const day = isToday ? t("schedule.today") : slot ? weekName(slot.weekday) : "";
  const status = !slot
    ? null
    : aired
      ? n != null
        ? t("schedule.airedEp", { n })
        : t("schedule.updated")
      : next
        ? n != null
          ? t("schedule.soonEp", { n })
          : t("schedule.soon")
        : n != null
          ? t("schedule.willAirEp", { day, time: slot.label, n })
          : t("schedule.willAir", { day, time: slot.label });
  return (
    <Link
      to={`/anime/${anime.id}`}
      className={cn(
        "group flex min-w-0 items-center gap-3.5 rounded-xl bg-surface-2 py-2.5 pr-4 pl-2.5 shadow-card transition-[transform,box-shadow] duration-200 hover:-translate-y-0.5 hover:shadow-pop",
        "touch:hover:translate-y-0 touch:hover:shadow-card touch:active:scale-[0.98] mobile:gap-3 mobile:pr-3",
        past && "opacity-75 hover:opacity-100",
        next && "ring-2 ring-accent/50",
      )}
    >
      <Cover src={anime.cover} alt="" className="h-20 w-14 shrink-0 rounded-lg mobile:h-[72px] mobile:w-[50px]" />
      <span className="flex min-w-0 flex-1 flex-col gap-1.5">
        <span className="truncate font-semibold transition-colors group-hover:text-accent touch:group-hover:text-fg mobile:text-[15px]" title={title}>
          {title}
        </span>
        <span className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-xs text-fg-subtle mobile:text-fg-muted">
          {anime.score != null && (
            <span className="flex items-center gap-1">
              <Star className="size-3 fill-amber-400 text-amber-400" />
              <span className="font-semibold text-fg tabular-nums">{anime.score.toFixed(1)}</span>
            </span>
          )}
          <span>{kind}</span>
        </span>
        {status && (
          <span
            className={cn(
              "flex h-[22px] items-center self-start rounded-md px-2 text-xs font-semibold tabular-nums",
              aired ? "bg-success/12 text-success" : next ? "bg-accent text-accent-fg" : "bg-surface-3 text-fg-muted",
            )}
          >
            {status}
          </span>
        )}
      </span>
      {followed && (
        <span aria-label={t("follow.following")} className="grid size-7 shrink-0 place-items-center rounded-full bg-accent-soft text-accent">
          <Heart className="size-3.5 fill-current" />
        </span>
      )}
    </Link>
  );
}

/** 下一部要更新的追番与倒计时 */
function nextUpOf(items: Item[], now: Date) {
  const timed = items.filter((i): i is Item & { slot: Slot } => !!i.slot);
  // 本周这一次已播的，下一次在下周同一时刻
  const nextAt = (i: Item & { slot: Slot }) => (i.slot.at.getTime() > now.getTime() ? i.slot.at.getTime() : i.slot.at.getTime() + WEEK_MS);
  const upcoming = [...timed].sort((a, b) => nextAt(a) - nextAt(b))[0];
  const left = upcoming ? nextAt(upcoming) - now.getTime() : 0;
  const hours = Math.floor(left / 3600_000);
  const minutes = Math.floor((left % 3600_000) / 60_000);
  const upcomingEp = upcoming ? weeklyCount(upcoming.anime.airing!.start, new Date(nextAt(upcoming))) : null;
  const sameDay = (a: Date) => lateNightWeekday(a) === lateNightWeekday(now) && Math.abs(a.getTime() - now.getTime()) < DAY_MS;
  return { upcoming, nextAt, hours, minutes, upcomingEp, sameDay };
}

/** 手机：右栏折叠为顶部一条「下一部更新」横幅，点开抽屉查看倒计时与本周追番 */
function MobileRail({ items, now, weekName }: { items: Item[]; now: Date; weekName: (w: number) => string }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  if (items.length === 0) return null;
  const { upcoming, nextAt, hours, minutes, sameDay } = nextUpOf(items, now);
  const countdown = hours >= 24 ? `${Math.floor(hours / 24)} ${t("schedule.daysLater")}` : `${hours}:${String(minutes).padStart(2, "0")} ${t("schedule.hoursLater")}`;
  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        aria-haspopup="dialog"
        className="flex min-h-12 items-center gap-3 rounded-xl bg-accent-soft px-3.5 py-2.5 text-left active:scale-[0.98]"
      >
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="text-xs font-semibold text-accent">{upcoming ? `${t("schedule.nextUp")} · ${countdown}` : t("schedule.overview")}</span>
          {upcoming && (
            <span className="truncate text-sm font-semibold">
              {displayName(upcoming.anime)}
              <span className="ml-1.5 text-xs font-normal text-fg-muted">
                {`${sameDay(new Date(nextAt(upcoming))) ? t("schedule.today") : weekName(upcoming.slot.weekday)} ${upcoming.slot.label}`}
              </span>
            </span>
          )}
        </span>
        <span className="shrink-0 text-xs text-fg-muted">{t("schedule.weekFollowing")} {items.length}</span>
        <ChevronRight className="size-4 shrink-0 text-fg-muted" />
      </button>
      <Sheet open={open} onOpenChange={setOpen} title={t("schedule.overview")}>
        <div onClick={(e) => (e.target as HTMLElement).closest("a") && setOpen(false)}>
          <Rail items={items} now={now} weekName={weekName} />
        </div>
      </Sheet>
    </>
  );
}

/** 右栏：下一部要更新的追番（倒计时）与本周追番一览 */
function Rail({ items, now, weekName }: { items: Item[]; now: Date; weekName: (w: number) => string }) {
  const { t } = useTranslation();
  if (items.length === 0) return null;
  const { upcoming, nextAt, hours, minutes, upcomingEp, sameDay } = nextUpOf(items, now);

  return (
    <aside aria-label={t("schedule.overview")} className="flex min-w-0 flex-[1_1_280px] flex-col gap-4">
      {upcoming && (
        <section className="rounded-xl bg-surface-2 p-4 shadow-card">
          <h2 className="text-[13px] font-semibold text-fg-muted">{t("schedule.nextUp")}</h2>
          <Link to={`/anime/${upcoming.anime.id}`} className="group mt-3 flex gap-3">
            <Cover src={upcoming.anime.cover} alt="" className="h-[92px] w-16 shrink-0 rounded-lg" />
            <div className="flex min-w-0 flex-col gap-1">
              <span className="leading-snug font-semibold transition-colors group-hover:text-accent">{displayName(upcoming.anime)}</span>
              <span className="text-xs text-fg-subtle">
                {[`${sameDay(new Date(nextAt(upcoming))) ? t("schedule.today") : weekName(upcoming.slot.weekday)} ${upcoming.slot.label}`, upcomingEp && (!upcoming.anime.eps || upcomingEp <= upcoming.anime.eps) ? t("schedule.ep", { n: upcomingEp }) : null]
                  .filter(Boolean)
                  .join(" · ")}
              </span>
              <span className="mt-auto text-[22px] leading-tight font-bold text-accent tabular-nums">
                {hours >= 24 ? Math.floor(hours / 24) : `${hours}:${String(minutes).padStart(2, "0")}`}
                <span className="ml-1 text-xs font-medium text-fg-subtle">{hours >= 24 ? t("schedule.daysLater") : t("schedule.hoursLater")}</span>
              </span>
            </div>
          </Link>
        </section>
      )}
      <section className="rounded-xl bg-surface-2 px-2 pt-4 pb-2 shadow-card">
        <h2 className="mx-2 flex items-baseline gap-2 text-[13px] font-semibold text-fg-muted">
          {t("schedule.weekFollowing")}
          <span className="font-medium text-fg-subtle">{t("schedule.count", { count: items.length })}</span>
        </h2>
        <ul className="mt-2 flex flex-col">
          {items.map((i) => {
            const aired = !!i.slot && i.slot.at.getTime() <= now.getTime();
            return (
              <li key={i.anime.id}>
                <Link to={`/anime/${i.anime.id}`} className="flex items-center gap-3 rounded-lg p-2 transition-colors hover:bg-surface-3 mobile:min-h-14 touch:active:bg-surface-3">
                  <Cover src={i.anime.cover} alt="" className="h-[52px] w-9 shrink-0 rounded-md" />
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="truncate font-semibold">{displayName(i.anime)}</span>
                    <span className="text-xs text-fg-subtle">{i.slot ? t("schedule.every", { day: weekName(i.slot.weekday), time: i.slot.label }) : t("schedule.noTime")}</span>
                  </span>
                  {i.slot && (
                    <span className={cn("text-xs font-semibold whitespace-nowrap", aired ? "text-success" : "text-accent")}>
                      {aired ? t("schedule.updated") : sameDay(i.slot.at) ? t("schedule.today") : weekName(i.slot.weekday)}
                    </span>
                  )}
                </Link>
              </li>
            );
          })}
        </ul>
      </section>
    </aside>
  );
}
