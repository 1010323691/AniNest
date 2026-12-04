import { useEffect, useRef, useState } from "react";
import { Heart, Star } from "lucide-react";
import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import { airedEps, displayName, titleSeason, weeklyCount, weeksSince, type AnimeSummary } from "@/types/anime";
import { Cover } from "./cover";
import { FollowButton } from "./follow-button";
import { Skeleton } from "@/components/ui/skeleton";
import { cn } from "@/lib/utils";

/**
 * `airing`：确定正在连载（在放送表里）。总集数未知时据此按开播日推算「更新至第几集」。
 * `slot`：时间表里的放送时刻（如「23:30」），代替副标题里的开播年月
 */
export function AnimeCard({ anime, followed, meta, airing, slot }: { anime: AnimeSummary; followed: boolean; meta?: string; airing?: boolean; slot?: string }) {
  const { t, i18n } = useTranslation();
  const title = displayName(anime);
  // 只在「刚追番」时让爱心弹一下，进入页面时已追的不播放
  const wasFollowed = useRef(followed);
  const [pop, setPop] = useState(false);
  useEffect(() => {
    if (followed && !wasFollowed.current) setPop(true);
    wasFollowed.current = followed;
  }, [followed]);
  const aired = airedEps(anime);
  // 只推算一年内开播的：柯南、航海王这类长寿番有长期停播和特别篇，按周推算会差很多
  const weeks = airing && !anime.eps && anime.airDate ? (anime.airing?.weekly ? weeklyCount(anime.airing.start) || null : weeksSince(anime.airDate)) : null;
  const soFar = weeks != null && weeks <= 52 ? weeks : null;
  // 连载中写「已播/总集数」并带绿点；已完结写「全 N 集」；未开播只写总集数。
  // 放在封面角标上，副标题只留日期与季数，窄卡片也不截断
  // 已开播：有精确时刻时以首播时刻为准（开播当天播出前还不算）
  const started = anime.airing?.weekly ? weeklyCount(anime.airing.start) > 0 : anime.airDate != null && weeksSince(anime.airDate) != null;
  const finished = anime.eps != null && aired == null && started;
  const episodes = meta
    ? null
    : anime.eps
      ? aired != null
        ? { text: t("anime.epsAiring", { aired, count: anime.eps }), live: true }
        : { text: finished ? t("anime.epsAll", { count: anime.eps }) : t("anime.eps", { count: anime.eps }), live: false }
      : soFar
        ? { text: t("anime.epsSoFar", { aired: soFar }), live: true }
        : null;
  const subtitle =
    meta ??
    [
      slot ?? (upcoming(anime.airDate) ? t("anime.airsOn", { date: monthDay(anime.airDate!, i18n.language) }) : anime.airDate?.slice(0, 7).replace("-", ".")),
      // 非 TV 条目（WEB 短片、OVA 等）标出类型，不显示季数
      anime.platform && anime.platform.toUpperCase() !== "TV" ? anime.platform : t("anime.seasonNo", { n: titleSeason(anime) }),
    ]
      .filter(Boolean)
      .join(" · ");

  return (
    <Link to={`/anime/${anime.id}`} className="group flex flex-col gap-2.5 rounded-lg outline-offset-4" aria-label={title}>
      <div className="relative">
        <Cover
          src={anime.cover}
          alt={title}
          className="aspect-[2/3] rounded-lg shadow-card ring-1 ring-border transition-[transform,box-shadow] duration-200 ease-out group-hover:-translate-y-1 group-hover:shadow-pop"
        />
        {anime.score != null && (
          <span className="absolute top-2 left-2 flex h-5 items-center gap-1 rounded-full bg-white/75 px-2 text-[11px] font-semibold text-neutral-800 tabular-nums shadow-sm ring-1 ring-black/5 backdrop-blur-md backdrop-saturate-150 dark:bg-black/55 dark:text-white dark:ring-white/15">
            <Star className="size-3 fill-amber-400 text-amber-400" />
            {anime.score.toFixed(1)}
          </span>
        )}
        {episodes && (
          <span
            className={cn(
              "absolute right-2 bottom-2 flex h-5 items-center gap-1.5 rounded-full bg-white/75 px-2 text-[11px] font-medium whitespace-nowrap text-neutral-800 tabular-nums shadow-sm ring-1 ring-black/5 backdrop-blur-md backdrop-saturate-150 transition-opacity duration-200 dark:bg-black/55 dark:text-white/95 dark:ring-white/15",
              // 未追番时悬停会在底部显示追番按钮，角标让位
              !followed && "group-hover:opacity-0 group-focus-within:opacity-0",
            )}
          >
            {episodes.live && <span aria-hidden className="size-1.5 shrink-0 rounded-full bg-emerald-500 shadow-[0_0_5px_rgb(16_185_129/0.8)] dark:bg-emerald-400" />}
            {episodes.text}
          </span>
        )}
        {followed && (
          <span aria-label={t("follow.following")} className={cn("absolute top-2 right-2 flex size-6 items-center justify-center rounded-full bg-accent text-accent-fg shadow-card", pop && "animate-heart-pop")}
            onAnimationEnd={() => setPop(false)}
          >
            <Heart className="size-3.5 fill-current" />
          </span>
        )}
        {!followed && (
          <div className="pointer-events-none absolute inset-x-0 bottom-0 flex justify-center rounded-b-lg bg-gradient-to-t from-black/70 to-transparent p-3 pt-10 opacity-0 transition-opacity duration-200 group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100">
            <FollowButton anime={anime} followed={false} size="sm" className="w-full" />
          </div>
        )}
      </div>
      <div className="min-w-0 px-0.5">
        <h3 className="truncate text-[13.5px] leading-snug font-medium" title={title}>{title}</h3>
        {subtitle && <p className="mt-1 truncate text-xs text-fg-subtle">{subtitle}</p>}
      </div>
    </Link>
  );
}

/** 开播日还没到（按本地日期） */
function upcoming(airDate: string | null): boolean {
  if (!airDate) return false;
  const [y, m, d] = airDate.split("-").map(Number);
  return !!y && !!m && !!d && new Date(y, m - 1, d).getTime() > Date.now();
}

/** 「1月10日」「Jan 10」 */
function monthDay(airDate: string, locale: string): string {
  const [y, m, d] = airDate.split("-").map(Number);
  return new Intl.DateTimeFormat(locale, { month: "short", day: "numeric" }).format(new Date(y!, m! - 1, d!));
}

export function AnimeGrid({ children }: { children: React.ReactNode }) {
  return <div className="grid grid-cols-[repeat(auto-fill,minmax(150px,1fr))] gap-x-5 gap-y-7">{children}</div>;
}

export function AnimeGridSkeleton({ count = 12 }: { count?: number }) {
  return (
    <AnimeGrid>
      {Array.from({ length: count }, (_, i) => (
        <div key={i} className="flex flex-col gap-2.5">
          <Skeleton className="aspect-[2/3] rounded-lg" />
          <Skeleton className="h-4 w-4/5" />
          <Skeleton className="h-3 w-2/5" />
        </div>
      ))}
    </AnimeGrid>
  );
}
