import { useEffect, useRef, useState, type MouseEvent } from "react";
import { ExternalLink, Heart, Info, Pause, Play, Star, Trash2 } from "lucide-react";
import { Link, useNavigate } from "react-router";
import { useTranslation } from "react-i18next";
import { airedEps, displayName, titleSeason, weeklyCount, weeksSince, type AnimeSummary } from "@/types/anime";
import { Cover } from "./cover";
import { FollowButton } from "./follow-button";
import { PickGroupDialog } from "./pick-group-dialog";
import { Skeleton } from "@/components/ui/skeleton";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { Sheet, SheetItem } from "@/components/ui/sheet";
import { useIsMobile, useIsTouch } from "@/hooks/useMedia";
import { useLongPress } from "@/hooks/useLongPress";
import { useSettings } from "@/hooks/useSettings";
import { useSubscribe, useSubscriptions, useUnsubscribe, useUpdateSubscription } from "@/hooks/useSubscriptions";
import { ipc } from "@/services/ipc";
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
  const soon = upcoming(anime.airDate);
  // 封面下方一行：左边写更新进度（连载中「更新至 a/n 集」、完结「全 N 集」、未开播写开播日），右边写季数或类型；
  // 上方一条细进度条：完结绿色，已追番主题色，其余灰色
  const progressText = soon
    ? t("anime.airsOn", { date: monthDay(anime.airDate!, i18n.language) })
    : anime.eps
      ? aired != null
        ? t("anime.epsUpTo", { aired, count: anime.eps })
        : finished
          ? t("anime.epsAll", { count: anime.eps })
          : t("anime.eps", { count: anime.eps })
      : soFar
        ? t("anime.epsSoFar", { aired: soFar })
        : anime.airDate?.slice(0, 7).replace("-", ".");
  const ratio = meta || soon || !anime.eps ? null : aired != null ? Math.min(1, aired / anime.eps) : finished ? 1 : 0;
  // 非 TV 条目（WEB 短片、OVA 等）标出类型，不显示季数
  const platformKind = !!anime.platform && anime.platform.toUpperCase() !== "TV";
  const kind = platformKind ? anime.platform : t("anime.seasonNo", { n: titleSeason(anime) });
  const left = meta ?? [slot, progressText].filter(Boolean).join(" · ");
  // 触屏：悬停才出现的追番按钮改为封面右下角常显的爱心；长按卡片弹出操作表
  const touch = useIsTouch();
  const [actions, setActions] = useState(false);
  const longPress = useLongPress(touch ? () => setActions(true) : undefined);
  // 选组弹窗渲染在 Link 之外，免得弹窗里的触摸事件冒泡到卡片的长按处理
  const follow = useFollowAction(anime);
  const mobile = useIsMobile();

  if (mobile) {
    // 手机：3:4 封面，评分与更新进度压在封面底部渐变上；左上状态角标，右上爱心；下方标题两行 + 一行元信息
    const shortProgress = soon
      ? t("anime.airsOn", { date: monthDay(anime.airDate!, i18n.language) })
      : anime.eps && aired != null
        ? t("anime.cardUpTo", { n: aired })
        : anime.eps
          ? finished
            ? t("anime.epsAll", { count: anime.eps })
            : t("anime.eps", { count: anime.eps })
          : soFar
            ? t("anime.cardUpTo", { n: soFar })
            : null;
    const badge = soon ? { label: t("anime.cardUpcoming"), className: "bg-[#2f9bd9]" } : platformKind ? { label: anime.platform, className: "bg-black/55" } : null;
    const month = anime.airDate ? monthOnly(anime.airDate, i18n.language) : null;
    const info = meta ?? [slot, month, platformKind ? null : anime.platform].filter(Boolean).join(" · ");
    return (
      <>
        <Link to={`/anime/${anime.id}`} className="flex min-w-0 flex-col gap-1.5 rounded-lg outline-offset-4 active:scale-[0.97] transition-transform" aria-label={title} {...longPress}>
          <div className="relative overflow-hidden rounded-lg">
            <Cover src={anime.cover} alt={title} className="aspect-[3/4] rounded-lg ring-1 ring-border" />
            {badge && <span className={cn("absolute top-1.5 left-1.5 flex h-[18px] max-w-[70%] items-center truncate rounded px-1.5 text-[11px] font-semibold text-white", badge.className)}>{badge.label}</span>}
            {(anime.score != null || shortProgress) && (
              <div className="pointer-events-none absolute inset-x-0 bottom-0 flex items-end justify-between gap-1 bg-gradient-to-t from-black/65 to-transparent px-1.5 pt-5 pb-1 text-[11px] whitespace-nowrap text-white tabular-nums">
                <span className="flex items-center gap-0.5">{anime.score != null && <><Star className="size-2.5 fill-current" />{anime.score.toFixed(1)}</>}</span>
                <span className="truncate">{shortProgress}</span>
              </div>
            )}
            <TouchHeart follow={follow} followed={followed} pop={pop} onPopEnd={() => setPop(false)} onOpenActions={() => setActions(true)} corner="top" />
          </div>
          <h3 className="line-clamp-2 min-h-[2.7em] text-[13.5px] leading-[1.35]" title={title}>{title}</h3>
          <p className="flex min-w-0 items-center gap-1 text-[11.5px] whitespace-nowrap text-fg-subtle">
            {followed && <span className="shrink-0 rounded bg-accent-soft px-1 text-[11px] leading-[18px] font-medium text-accent">{t("anime.cardFollowed")}</span>}
            <span className="truncate tabular-nums">{info}</span>
          </p>
        </Link>
        <CardActions anime={anime} followed={followed} follow={follow} open={actions} onOpenChange={setActions} />
        {follow.dialog}
      </>
    );
  }

  return (
    <>
      <Link
        to={`/anime/${anime.id}`}
        className="group flex flex-col gap-2.5 rounded-lg outline-offset-4 touch:transition-transform touch:active:scale-[0.97] mobile:gap-1.5"
        aria-label={title}
        {...longPress}
      >
        <div className="relative">
          <Cover
            src={anime.cover}
            alt={title}
            className="aspect-[2/3] rounded-lg shadow-card ring-1 ring-border transition-[transform,box-shadow] duration-200 ease-out group-hover:-translate-y-1 group-hover:shadow-pop touch:group-hover:translate-y-0 touch:group-hover:shadow-card mobile:rounded-[10px]"
          />
          {anime.score != null && (
            <span className="absolute top-2 left-2 flex h-5 items-center gap-1 rounded-full mobile:top-1.5 mobile:left-1.5 mobile:px-1.5 mobile:text-xs bg-white/75 px-2 text-[11px] font-semibold text-neutral-800 tabular-nums shadow-sm ring-1 ring-black/5 backdrop-blur-md backdrop-saturate-150 dark:bg-black/55 dark:text-white dark:ring-white/15">
              <Star className="size-3 fill-amber-400 text-amber-400" />
              {anime.score.toFixed(1)}
            </span>
          )}
          {followed && (
            <span aria-label={t("follow.following")} className={cn("absolute top-2 right-2 flex size-6 items-center justify-center rounded-full bg-accent text-accent-fg shadow-card touch:hidden", pop && "animate-heart-pop")}
              onAnimationEnd={() => setPop(false)}
            >
              <Heart className="size-3.5 fill-current" />
            </span>
          )}
          {!followed && (
            <div className="pointer-events-none absolute inset-x-0 bottom-0 flex justify-center rounded-b-lg bg-gradient-to-t from-black/70 to-transparent p-3 pt-10 opacity-0 transition-opacity duration-200 group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100 touch:hidden">
              <FollowButton anime={anime} followed={false} size="sm" className="w-full" />
            </div>
          )}
          {touch && <TouchHeart follow={follow} followed={followed} pop={pop} onPopEnd={() => setPop(false)} onOpenActions={() => setActions(true)} />}
        </div>
        <div className="min-w-0 px-0.5">
          <h3 className="truncate text-[13.5px] leading-snug font-medium transition-colors group-hover:text-accent touch:group-hover:text-fg mobile:line-clamp-2 mobile:text-sm mobile:whitespace-normal" title={title}>{title}</h3>
          {ratio != null && (
            <div aria-hidden className="mt-1.5 h-[3px] overflow-hidden rounded-full bg-surface-3">
              <div className={cn("h-full rounded-full", ratio >= 1 ? "bg-success" : followed ? "bg-accent" : "bg-fg-subtle/45")} style={{ width: `${ratio * 100}%` }} />
            </div>
          )}
          <div className="mt-1.5 flex items-center justify-between gap-2 text-xs whitespace-nowrap text-fg-subtle mobile:mt-1 mobile:gap-1 mobile:text-fg-muted">
            <span className="min-w-0 truncate tabular-nums">{left}</span>
            {/* 手机卡片窄：「第 N 季」让位给更新进度，WEB / OVA 等平台标记仍保留 */}
            {!meta && <span className={cn("shrink-0", !platformKind && "mobile:hidden")}>{kind}</span>}
          </div>
        </div>
      </Link>
      {touch && <CardActions anime={anime} followed={followed} follow={follow} open={actions} onOpenChange={setActions} />}
      {follow.dialog}
    </>
  );
}

/** 触屏：封面右下角常显的爱心（44px 点击区）。未追番点了直接追番；已追番点了打开操作表，不会一点就取消 */
function TouchHeart({ follow, followed, pop, onPopEnd, onOpenActions, corner = "bottom" }: { follow: FollowAction; followed: boolean; pop: boolean; onPopEnd: () => void; onOpenActions: () => void; corner?: "top" | "bottom" }) {
  const { t } = useTranslation();
  const stop = (e: MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
  };
  return (
    <>
      <button
        type="button"
        aria-label={followed ? t("follow.following") : t("follow.follow")}
        disabled={follow.pending}
        onClick={(e) => {
          stop(e);
          if (followed) onOpenActions();
          else follow.run();
        }}
        className={cn("absolute right-0 flex size-11 justify-end p-1.5", corner === "top" ? "top-0 items-start" : "bottom-0 items-end")}
      >
        <span
          onAnimationEnd={onPopEnd}
          className={cn(
            "flex size-7 items-center justify-center rounded-full shadow-card",
            followed ? "bg-accent text-accent-fg" : "bg-white/90 text-neutral-500 dark:bg-black/55 dark:text-white/85",
            pop && "animate-heart-pop",
            follow.pending && "opacity-60",
          )}
        >
          <Heart className={cn("size-3.5", followed && "fill-current")} />
        </span>
      </button>
    </>
  );
}

/** 追番：指定字幕组模式下先弹选组抽屉，否则直接追番 */
type FollowAction = ReturnType<typeof useFollowAction>;

function useFollowAction(anime: AnimeSummary) {
  const subscribe = useSubscribe();
  const settings = useSettings();
  const [picking, setPicking] = useState(false);
  const pinned = settings.data?.subscription.selectionMode === "pinnedGroup";
  return {
    pending: subscribe.isPending,
    run: () => (pinned ? setPicking(true) : subscribe.mutate(anime)),
    dialog: picking ? <PickGroupDialog anime={anime} open={picking} onOpenChange={setPicking} /> : null,
  };
}

/** 长按卡片（或点已追番的爱心）弹出的操作表 */
function CardActions({ anime, followed, follow, open, onOpenChange }: { anime: AnimeSummary; followed: boolean; follow: FollowAction; open: boolean; onOpenChange: (open: boolean) => void }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { data: subs } = useSubscriptions();
  const sub = followed ? subs?.find((s) => s.animeId === anime.id) : undefined;
  const update = useUpdateSubscription();
  const unsubscribe = useUnsubscribe();
  const title = displayName(anime);
  const close = () => onOpenChange(false);
  const meta = [anime.score != null ? `★ ${anime.score.toFixed(1)}` : null, anime.airDate?.slice(0, 7).replace("-", ".")].filter(Boolean).join(" · ");
  return (
    <>
      <Sheet
        open={open}
        onOpenChange={onOpenChange}
        title={
          <span className="flex items-center gap-3">
            <Cover src={anime.cover} alt="" className="h-[60px] w-10 shrink-0 rounded-md" />
            <span className="flex min-w-0 flex-col">
              <span className="line-clamp-2">{title}</span>
              {meta && <span className="mt-0.5 text-[13px] font-normal text-fg-muted">{meta}</span>}
            </span>
          </span>
        }
      >
        <div className="flex flex-col">
          {!followed && (
            <SheetItem
              onSelect={() => {
                close();
                follow.run();
              }}
            >
              <Heart />
              {t("follow.follow")}
            </SheetItem>
          )}
          <SheetItem
            onSelect={() => {
              close();
              navigate(`/anime/${anime.id}`);
            }}
          >
            <Info />
            {t("follow.viewDetail")}
          </SheetItem>
          {sub && (
            <SheetItem
              onSelect={() => {
                close();
                update.mutate({ id: sub.id, patch: { status: sub.status === "paused" ? "active" : "paused" } });
              }}
            >
              {sub.status === "paused" ? <Play /> : <Pause />}
              {sub.status === "paused" ? t("follow.resume") : t("follow.pause")}
            </SheetItem>
          )}
          <SheetItem
            onSelect={() => {
              close();
              void ipc.openBangumi(anime.id);
            }}
          >
            <ExternalLink />
            {t("player.openBangumi")}
          </SheetItem>
          {sub && (
            <ConfirmDialog
              trigger={
                // 作为 Radix 触发器需要原生按钮接收 onClick / ref，外观与 SheetItem 一致
                <button type="button" className="flex min-h-[52px] w-full items-center gap-3 text-left text-base text-danger active:bg-surface-3 [&_svg]:size-5">
                  <Trash2 />
                  {t("follow.unfollow")}
                </button>
              }
              title={t("follow.unfollowConfirmTitle", { name: title })}
              description={t("follow.unfollowDeleteDesc")}
              confirmLabel={t("follow.unfollowConfirm")}
              danger
              onConfirm={() => {
                close();
                unsubscribe.mutate(sub);
              }}
            />
          )}
        </div>
      </Sheet>
    </>
  );
}

/** 开播日还没到（按本地日期） */
function upcoming(airDate: string | null): boolean {
  if (!airDate) return false;
  const [y, m, d] = airDate.split("-").map(Number);
  return !!y && !!m && !!d && new Date(y, m - 1, d).getTime() > Date.now();
}

/** 「10月」「Oct」 */
function monthOnly(airDate: string, locale: string): string {
  const [y, m] = airDate.split("-").map(Number);
  return y && m ? new Intl.DateTimeFormat(locale, { month: "short" }).format(new Date(y, m - 1, 1)) : "";
}

/** 「1月10日」「Jan 10」 */
function monthDay(airDate: string, locale: string): string {
  const [y, m, d] = airDate.split("-").map(Number);
  return new Intl.DateTimeFormat(locale, { month: "short", day: "numeric" }).format(new Date(y!, m! - 1, d!));
}

export function AnimeGrid({ children }: { children: React.ReactNode }) {
  return <div className="grid grid-cols-[repeat(auto-fill,minmax(150px,1fr))] gap-x-5 gap-y-7 mobile:grid-cols-3 mobile:gap-x-2 mobile:gap-y-3">{children}</div>;
}

export function AnimeGridSkeleton({ count = 12 }: { count?: number }) {
  return (
    <AnimeGrid>
      {Array.from({ length: count }, (_, i) => (
        <div key={i} className="flex flex-col gap-2.5">
          <Skeleton className="aspect-[2/3] rounded-lg mobile:aspect-[3/4]" />
          <Skeleton className="h-4 w-4/5" />
          <Skeleton className="h-3 w-2/5" />
        </div>
      ))}
    </AnimeGrid>
  );
}
