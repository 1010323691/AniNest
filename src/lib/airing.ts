import type { AnimeSummary, Episode } from "@/types/anime";

/**
 * 时间表的「深夜口径」：凌晨 5 点前播出的算前一天，写成「周三 25:00」。
 * 与 Bangumi、字幕组的习惯一致；按浏览器所在时区换算，NAS 与浏览器时区不同也正确。
 */
const LATE_NIGHT_MS = 5 * 3600_000;
const WEEK_MS = 7 * 86_400_000;

/** 深夜口径下 `t` 是星期几（1 = 周一 … 7 = 周日） */
export function lateNightWeekday(t: Date = new Date()): number {
  const shifted = new Date(t.getTime() - LATE_NIGHT_MS);
  return ((shifted.getDay() + 6) % 7) + 1;
}

/** 本周（深夜口径）的那一次放送时刻：周期起点按整周推到离 `now` 最近的一次 */
function thisWeek(start: number, now: Date): Date {
  const startMs = start * 1000;
  const weeks = Math.round((now.getTime() - startMs) / WEEK_MS);
  return new Date(startMs + Math.max(weeks, 0) * WEEK_MS);
}

export interface Slot {
  /** 本周这一次的放送时刻 */
  at: Date;
  /** 深夜口径的星期（1 = 周一） */
  weekday: number;
  /** 深夜口径的当天分钟数（凌晨 1 点为 25 × 60），用于排序 */
  minutes: number;
  /** 「23:30」「25:00」 */
  label: string;
}

/** 本地时区、深夜口径的时刻：凌晨 1 点写成「25:00」 */
function clock(at: Date): { minutes: number; label: string } {
  let minutes = at.getHours() * 60 + at.getMinutes();
  if (minutes < LATE_NIGHT_MS / 60_000) minutes += 24 * 60;
  return { minutes, label: `${String(Math.floor(minutes / 60)).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}` };
}

/** 每周放送的番在本地时区的放送时刻；没有精确时刻时为 null */
export function slotOf(a: Pick<AnimeSummary, "airing">, now = new Date()): Slot | null {
  if (!a.airing?.weekly) return null;
  const at = thisWeek(a.airing.start, now);
  return { at, weekday: lateNightWeekday(at), ...clock(at) };
}

const DAY_MS = 86_400_000;
const JST_MS = 9 * 3600_000;

export interface NextEpisode {
  /** 第几集 */
  n: number;
  /** 深夜口径的星期（1 = 周一） */
  weekday: number;
  /** 「24:00」 */
  time: string;
  /** 播出时刻 */
  at: Date;
}

/**
 * 下一集何时播出：日期取 Bangumi 分集表（能反映停播周），时刻取放送周期。
 * Bangumi 的分集日期按深夜口径记（日本时间周四 0:00 播出记为周三），所以凌晨档要顺延一天。
 * 没有精确时刻、已完结或分集表没有日期时为 null。
 */
export function nextEpisode(a: Pick<AnimeSummary, "airing"> & { episodes: Episode[] }, now = new Date()): NextEpisode | null {
  const airing = a.airing;
  if (!airing?.weekly || (airing.end != null && airing.end * 1000 <= now.getTime())) return null;
  const startMs = airing.start * 1000;
  const timeOfDay = (((startMs + JST_MS) % DAY_MS) + DAY_MS) % DAY_MS;
  const lateNight = timeOfDay < LATE_NIGHT_MS;
  for (const e of a.episodes) {
    const [y, m, d] = (e.airdate ?? "").split("-").map(Number);
    if (!y || !m || !d || e.ep == null) continue;
    const at = Date.UTC(y, m - 1, d) - JST_MS + timeOfDay + (lateNight ? DAY_MS : 0);
    if (at <= now.getTime()) continue;
    // 与放送周期对不上一天以上（分集日期或周期有误）：不显示，宁缺勿错
    const drift = (((at - startMs) % (7 * DAY_MS)) + 7 * DAY_MS) % (7 * DAY_MS);
    if (Math.min(drift, 7 * DAY_MS - drift) > DAY_MS) return null;
    const date = new Date(at);
    return { n: e.ep, weekday: lateNightWeekday(date), time: clock(date).label, at: date };
  }
  return null;
}
