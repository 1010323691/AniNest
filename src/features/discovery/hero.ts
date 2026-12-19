import type { AnimeSummary } from "@/types/anime";

const WEEK_MS = 7 * 86_400_000;
const JST_MS = 9 * 3600_000;
/** 头图几页 */
export const HERO_COUNT = 5;
export interface LatestEpisode {
  /** 最新一集的播出时刻（毫秒） */
  at: number;
  /** 第几集（按每周一集推算；停播周可能差一两集） */
  n: number;
}

/**
 * 最新一集何时播出：有精确放送周期（bangumi-data）按周期，没有就按 Bangumi 开播日每周一集推算；
 * 不超过总集数，已完结的不晚于完结时刻。未开播或缺日期时为 null
 */
export function latestEpisode(a: Pick<AnimeSummary, "airDate" | "eps" | "airing">, now = Date.now()): LatestEpisode | null {
  let start: number | null = null;
  if (a.airing?.weekly) start = a.airing.start * 1000;
  else if (a.airDate) {
    const [y, m, d] = a.airDate.split("-").map(Number);
    // Bangumi 的日期按日本时间记
    if (y && m && d) start = Date.UTC(y, m - 1, d) - JST_MS;
  }
  if (start == null || start > now) return null;
  let weeks = Math.floor((now - start) / WEEK_MS);
  if (a.eps && a.eps > 0) weeks = Math.min(weeks, a.eps - 1);
  let at = start + weeks * WEEK_MS;
  const end = a.airing?.end != null ? a.airing.end * 1000 : null;
  // 已完结：时刻不晚于完结时刻，集数也按完结时刻算（总集数未知时不会一直往上涨）
  if (end != null && end <= now && end < at) {
    at = Math.max(start, end);
    weeks = Math.floor((at - start) / WEEK_MS);
  }
  return { at, n: weeks + 1 };
}

export interface HeroCandidate {
  anime: AnimeSummary;
  latest: LatestEpisode;
}

/** 头图：按最新一集的播出时刻从近到远取前几部；同一时刻保持原来的热度顺序 */
export function heroCandidates(items: AnimeSummary[], now = Date.now()): HeroCandidate[] {
  return items
    .map((anime) => ({ anime, latest: latestEpisode(anime, now) }))
    .filter((c): c is HeroCandidate => c.latest != null)
    .sort((a, b) => b.latest.at - a.latest.at)
    .slice(0, HERO_COUNT);
}

export interface BannerResult {
  /** AniList 能否连通（或有缓存） */
  available: boolean;
  banners: Record<string, string>;
}

export interface HeroSlide extends HeroCandidate {
  banner?: string;
}

/** 给头图配横幅：AniList 有横幅的用横幅；没有、连不上或还没查完的不配，显示封面合成的横幅 */
export function withBanners(candidates: HeroCandidate[], result: BannerResult | undefined): HeroSlide[] {
  return candidates.map((c) => ({ ...c, banner: result?.available ? result.banners[String(c.anime.id)] : undefined }));
}
