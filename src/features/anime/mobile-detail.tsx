import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { ArrowDownWideNarrow, ArrowUpNarrowWide, Bell, ChevronLeft, ChevronRight, ExternalLink, FolderCog, Layers, Play, RefreshCw, Star, Users } from "lucide-react";
import { Cover } from "@/components/anime/cover";
import { FollowButton } from "@/components/anime/follow-button";
import { subtitleLabel } from "@/components/anime/group-version-list";
import { EpisodeCard, EpisodeCardGrid, EpisodeStrip, episodeRanges, type EpisodeBadge } from "@/components/mobile/episode-card";
import { TextTabs } from "@/components/mobile/text-tabs";
import { Button } from "@/components/ui/button";
import { Sheet } from "@/components/ui/sheet";
import { useNow } from "@/hooks/useNow";
import { useRefreshSubscription } from "@/hooks/useSubscriptions";
import { nextEpisode } from "@/lib/airing";
import { formatBytes, formatDuration } from "@/lib/format";
import { cn } from "@/lib/utils";
import { ipc } from "@/services/ipc";
import { displayName, type AnimeDetail, type Episode } from "@/types/anime";
import type { MediaFile } from "@/types/library";
import { OnlineResumeButton, useOnlineEpisodes } from "@/features/online/online-entry";
import { EpisodeSheet, FileList, ManageToggle, OtherFiles, PlayerNotice, useLibraryPlayback, useManaging, type LibraryPlayback } from "@/features/library/episodes";
import { MoreMenu, SubscriptionMenu } from "./anime-page";
import { needsDownloadRange, SubscriptionPanel, SubscriptionSettingsFields } from "./subscription-panel";
import { Summary } from "./summary";

/* ─────────────── 通用片段：番剧详情与未识别本地番共用 ─────────────── */

/**
 * 手机二级页外壳：自身是滚动容器；顶部「‹ / ···」浮在头图上，滚过头图后变成带标题的实底顶栏。
 * 状态栏区域在头图可见时盖一层封面色，滚动后与顶栏同色。
 */
export function MobileHeroPage({ title, cover, actions, hero, children }: { title: string; cover: string | null; actions?: ReactNode; hero: ReactNode; children: ReactNode }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const scroller = useRef<HTMLDivElement>(null);
  const [solid, setSolid] = useState(false);
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const on = () => setSolid(el.scrollTop > 150);
    el.addEventListener("scroll", on, { passive: true });
    return () => el.removeEventListener("scroll", on);
  }, []);

  return (
    <div ref={scroller} className="relative h-full overflow-y-auto overscroll-contain bg-bg">
      {/* 状态栏区域：头图可见时用封面模糊色，滚动后变实底 */}
      <div aria-hidden className={cn("fixed inset-x-0 top-0 z-30 h-[env(safe-area-inset-top)] overflow-hidden transition-colors", solid ? "bg-surface" : "bg-black/30")}>
        {!solid && cover && <Cover src={cover} alt="" className="absolute inset-0 size-full scale-150 blur-2xl" />}
      </div>
      <div
        className={cn(
          "sticky top-0 z-20 -mb-12 flex h-12 items-center gap-1 px-1 transition-colors duration-200",
          solid ? "border-b border-border bg-surface/95 text-fg backdrop-blur-xl" : "text-white",
        )}
      >
        <button type="button" aria-label={t("common.back")} onClick={() => navigate(-1)} className="flex size-11 shrink-0 items-center justify-center rounded-full active:bg-black/10">
          <ChevronLeft className="size-6" />
        </button>
        <p aria-hidden className={cn("min-w-0 flex-1 truncate text-center text-[17px] font-semibold transition-opacity", solid ? "opacity-100" : "opacity-0")}>
          {title}
        </p>
        <div className="flex size-11 shrink-0 items-center justify-center">{actions}</div>
      </div>
      {hero}
      {children}
    </div>
  );
}

/** 模糊封面铺底的头部：左封面、右标题等信息；下沿留出主操作卡压上来的空间 */
export function MobileHero({ cover, title, children }: { cover: string | null; title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="relative overflow-hidden pt-12 pb-10 text-white">
      <div aria-hidden className="pointer-events-none absolute inset-0">
        {cover && <Cover src={cover} alt="" className="absolute -inset-8 size-[calc(100%+4rem)] scale-110 blur-2xl saturate-150" />}
        <div className="absolute inset-0 bg-gradient-to-b from-black/30 to-black/60" />
      </div>
      <div className="relative flex gap-3.5 px-4 pt-1.5">
        <Cover src={cover} alt={title} className="h-[140px] w-[100px] shrink-0 rounded-lg shadow-pop ring-1 ring-white/10" />
        <div className="flex min-w-0 flex-1 flex-col gap-1.5 pt-1">{children}</div>
      </div>
    </section>
  );
}

/** 头图下沿的白色主操作卡（负 margin 压在头图上） */
export function MobileActionCard({ children }: { children: ReactNode }) {
  return <div className="relative mx-3 -mt-7 flex flex-col gap-3 rounded-xl bg-surface-2 p-3 shadow-card">{children}</div>;
}

/** 白色圆角内容块 */
export function Block({ children, className }: { children: ReactNode; className?: string }) {
  return <section className={cn("rounded-xl bg-surface-2 p-3", className)}>{children}</section>;
}

/** 块标题：左标题，右侧灰字说明 + ›（可点击） */
export function BlockHead({ title, note, onClick }: { title: string; note?: ReactNode; onClick?: () => void }) {
  const inner = (
    <>
      <h2 className="shrink-0 text-base font-bold">{title}</h2>
      {(note || onClick) && (
        <span className="flex min-w-0 items-center gap-0.5 text-[12.5px] text-fg-subtle">
          <span className="truncate">{note}</span>
          {onClick && <ChevronRight className="size-4 shrink-0" />}
        </span>
      )}
    </>
  );
  return onClick ? (
    <button type="button" onClick={onClick} className="-mx-1 -mt-1 mb-2 flex min-h-11 w-[calc(100%+0.5rem)] items-center justify-between gap-3 rounded-lg px-1 text-left active:bg-surface-3/60">
      {inner}
    </button>
  ) : (
    <div className="mb-2 flex min-h-8 items-center justify-between gap-3">{inner}</div>
  );
}

/** 一排图标操作 */
export function IconActions({ children }: { children: ReactNode }) {
  return <div className="flex justify-around">{children}</div>;
}

export function IconAction({ icon, label, onClick, active, disabled, dot }: { icon: ReactNode; label: string; onClick?: () => void; active?: boolean; disabled?: boolean; dot?: boolean }) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      className={cn(
        "relative flex min-h-14 w-16 flex-col items-center justify-center gap-1 rounded-lg text-xs active:bg-surface-3/60 disabled:opacity-50 [&_svg]:size-6",
        active ? "text-accent" : "text-fg-muted",
      )}
    >
      {icon}
      <span className="max-w-full truncate">{label}</span>
      {dot && <span aria-hidden className="absolute top-1.5 right-4 size-2 rounded-full bg-danger" />}
    </button>
  );
}

/** 列表单元：标题、右侧当前值、› */
export function Cell({ label, value, onClick, dot }: { label: string; value?: ReactNode; onClick?: () => void; dot?: boolean }) {
  return (
    <button type="button" onClick={onClick} className="flex min-h-[52px] w-full items-center gap-3 border-b border-border px-3 text-left text-[15px] last:border-b-0 active:bg-surface-3/60">
      <span className="flex shrink-0 items-center gap-1.5">
        {label}
        {dot && <span aria-hidden className="size-1.5 rounded-full bg-danger" />}
      </span>
      <span className="ml-auto flex min-w-0 items-center gap-0.5 text-sm text-fg-subtle">
        <span className="truncate">{value}</span>
        <ChevronRight className="size-4 shrink-0" />
      </span>
    </button>
  );
}

/** 主按钮文字：继续第 N 集 · 看到的位置 / 播放第 N 集 / 播放 */
export function usePlayLabel(pb: LibraryPlayback) {
  const { t } = useTranslation();
  const next = pb.next;
  if (next?.episode == null) return t("player.play");
  const pos = next.position ?? 0;
  return pos > 5 ? `${t("player.resumeEp", { n: next.episode })} · ${formatDuration(pos)}` : t("player.playEp", { n: next.episode });
}

export function MobilePlayButton({ pb, className }: { pb: LibraryPlayback; className?: string }) {
  const label = usePlayLabel(pb);
  if (!pb.list.length) return null;
  return (
    <Button size="lg" variant="primary" className={cn("h-11 min-w-0 gap-1.5 rounded-full px-3.5 text-[15px]", className)} disabled={!pb.next || !pb.canPlay} onClick={() => pb.next && pb.play(pb.next)}>
      <Play className="fill-current" />
      <span className="truncate">{label}</span>
    </Button>
  );
}

/** 选集抽屉：说明、分段 Tab、倒序 / 管理文件，两列集卡；底部可附「其他文件」 */
export function EpisodesSheet({
  open,
  onOpenChange,
  description,
  count,
  renderCard,
  onManage,
  footer,
}: {
  open: boolean;
  onOpenChange: (v: boolean) => void;
  description?: ReactNode;
  /** 集卡总数（按顺序 0..count-1 渲染） */
  count: number;
  renderCard: (index: number) => ReactNode;
  onManage?: () => void;
  footer?: ReactNode;
}) {
  const { t } = useTranslation();
  const ranges = episodeRanges(count);
  const [range, setRange] = useState("0");
  const [desc, setDesc] = useState(false);
  const [from, to] = ranges[Number(range)] ?? [0, count];
  const indexes = Array.from({ length: to - from }, (_, i) => from + i);
  if (desc) indexes.reverse();
  return (
    <Sheet open={open} onOpenChange={onOpenChange} title={t("player.episodes")} description={description}>
      <div className="flex flex-col gap-3">
        <div className="flex items-center gap-1">
          {ranges.length > 0 ? (
            <TextTabs
              aria-label={t("player.episodes")}
              className="min-w-0 flex-1 border-b-0 [&_[role=tablist]]:px-0"
              value={range}
              onChange={setRange}
              options={ranges.map(([a, b], i) => ({ value: String(i), label: `${a + 1}-${b}` }))}
            />
          ) : (
            <span className="flex-1" />
          )}
          <button type="button" onClick={() => setDesc(!desc)} className="flex h-10 shrink-0 items-center gap-1 rounded-lg px-2 text-[13px] text-fg-muted active:bg-surface-3">
            {desc ? <ArrowUpNarrowWide className="size-4" /> : <ArrowDownWideNarrow className="size-4" />}
            {t(desc ? "player.orderAsc" : "player.orderDesc")}
          </button>
          {onManage && (
            <button type="button" aria-label={t("library.manageFiles")} onClick={onManage} className="flex size-10 shrink-0 items-center justify-center rounded-lg text-fg-muted active:bg-surface-3">
              <FolderCog className="size-[18px]" />
            </button>
          )}
        </div>
        <EpisodeCardGrid>{indexes.map((i) => renderCard(i))}</EpisodeCardGrid>
        {footer}
      </div>
    </Sheet>
  );
}

/* ─────────────── 番剧详情（手机） ─────────────── */

type Tile = { e: Episode; n: number; key: number; file?: MediaFile; aired: boolean };

export function MobileDetail({ anime }: { anime: AnimeDetail }) {
  const { t } = useTranslation();
  const sub = anime.subscription;
  const title = displayName(anime);
  const next = nextEpisode(anime);
  const pb = useLibraryPlayback(anime.id, title);
  const online = useOnlineEpisodes(anime.id, title);
  const [managing, toggleManaging] = useManaging(pb);
  const refresh = useRefreshSubscription();
  const [sheet, setSheet] = useState<"episodes" | "settings" | "releases" | null>(null);
  const [detail, setDetail] = useState<number | null>(null);

  // Bangumi 的放送日期是日本日期：按日本时间（UTC+9）的今天比较
  const todayStr = new Date(Date.now() + 9 * 3600_000).toISOString().slice(0, 10);
  const { tiles, others, latestAired } = useMemo(() => {
    const byEpisode = new Map<number, MediaFile>();
    for (const f of pb.list) {
      if (f.episode == null) continue;
      const cur = byEpisode.get(f.episode);
      if (!cur || (cur.missing && !f.missing)) byEpisode.set(f.episode, f);
    }
    const shown = new Set<number>();
    const tiles: Tile[] = anime.episodes.map((e) => {
      const n = e.ep ?? e.sort;
      const key = n;
      const file = byEpisode.get(key);
      if (file) shown.add(file.id);
      const aired = (!e.airdate || e.airdate <= todayStr) && (next == null || e.ep == null || e.ep < next.n);
      return { e, n, key, file, aired: aired || !!file };
    });
    const latestAired = tiles.reduce((m, x) => (x.aired ? Math.max(m, x.n) : m), 0);
    return { tiles, others: pb.list.filter((f) => !shown.has(f.id)), latestAired };
    // next 每次渲染都是新对象，只依赖集数
  }, [anime.episodes, pb.list, todayStr, next?.n]);

  const present = pb.list.filter((f) => !f.missing);
  const size = present.reduce((n, f) => n + (f.size ?? 0), 0);
  const current = pb.list.find((f) => f.id === pb.playingId) ?? pb.next;
  const meta = [anime.platform, anime.airDate?.slice(0, 7).replace("-", "."), anime.eps ? t("anime.eps", { count: anime.eps }) : null].filter(Boolean).join(" · ");
  const tags = anime.tags.filter((tag) => tag !== title && tag !== anime.name && !/^\d{4}年\d{1,2}月$/.test(tag)).slice(0, 8);

  const badgeOf = (x: Tile): EpisodeBadge => (x.file && !x.file.missing ? "downloaded" : !x.aired ? "unaired" : x.n === latestAired ? "new" : "missing");
  const tap = (x: Tile) => {
    if (online && x.aired) {
      setSheet(null);
      online.play(x.n, x.e.nameCn || x.e.name || "");
    } else if (x.file && !x.file.missing && pb.canPlay) {
      setSheet(null);
      pb.play(x.file);
    } else setDetail(x.e.id);
  };
  const card = (x: Tile) => {
    const playing = !!x.file && x.file.id === current?.id;
    return (
      <EpisodeCard
        key={x.e.id}
        n={x.n}
        title={x.e.nameCn || x.e.name || undefined}
        badge={badgeOf(x)}
        watched={!!x.file?.finished || !!online?.watched.has(x.n)}
        playing={playing}
        progress={playing && x.file?.duration ? (x.file.position ?? 0) / x.file.duration : undefined}
        dim={!x.aired}
        onClick={() => tap(x)}
      />
    );
  };
  const detailTile = tiles.find((x) => x.e.id === detail);
  const episodesNote = [latestAired > 0 && t("anime.updatedTo", { n: latestAired }), present.length > 0 && t("anime.downloadedStat", { count: present.length })].filter(Boolean).join(" · ");
  const manage = () => {
    setSheet(null);
    if (!managing) toggleManaging();
  };
  const groupValue = sub ? [sub.groupName ?? t("anime.auto"), sub.resolution ?? t("anime.followGlobal")].join(" · ") : "";
  const subtitleValue = sub?.subtitle ? subtitleLabel(t, sub.subtitle, null) : null;

  return (
    <MobileHeroPage title={title} cover={anime.cover} actions={<MoreMenu anime={anime} />} hero={
      <MobileHero cover={anime.cover} title={title}>
        <h1 data-selectable className="line-clamp-2 text-xl leading-tight font-bold">
          {title}
        </h1>
        {anime.nameCn && anime.name !== anime.nameCn && <p className="line-clamp-1 text-[12.5px] opacity-85">{anime.name}</p>}
        {meta && <p className="text-[12.5px] opacity-90">{meta}</p>}
        {anime.score != null && (
          <p className="mt-1 flex items-baseline gap-1.5">
            <Star className="size-4 self-center fill-amber-300 text-amber-300" />
            <b className="text-[26px] leading-none text-amber-300 tabular-nums">{anime.score.toFixed(1)}</b>
            <span className="text-xs opacity-85">{anime.rank != null ? t("anime.rank", { n: anime.rank }) : t("anime.bangumiScore")}</span>
          </p>
        )}
      </MobileHero>
    }>
      <MobileActionCard>
        <div className="flex gap-2.5">
          {online ? <OnlineResumeButton online={online} compact className="flex-[1.7]" /> : pb.list.length > 0 && <MobilePlayButton pb={pb} className="flex-[1.7]" />}
          {sub ? (
            <SubscriptionMenu anime={anime} className="h-11 min-w-0 flex-1 rounded-full border-transparent bg-surface-3 px-3 text-[15px]" />
          ) : (
            <FollowButton
              anime={anime}
              followed={false}
              size="lg"
              variant={pb.list.length ? "outline" : "primary"}
              className={cn("h-11 min-w-0 flex-1 rounded-full text-[15px]", pb.list.length > 0 && "border-transparent bg-surface-3 px-3 text-fg")}
            />
          )}
        </div>
        <IconActions>
          {sub && <IconAction icon={<Users />} label={t("subscription.group")} onClick={() => setSheet("settings")} />}
          {sub && <IconAction icon={<Layers />} label={t("subscription.releases")} dot={!!sub.lastError} onClick={() => setSheet("releases")} />}
          {sub && <IconAction icon={<RefreshCw className={cn(refresh.isPending && "animate-spin")} />} label={t("follow.refresh")} disabled={refresh.isPending} onClick={() => refresh.mutate(sub)} />}
          {pb.list.length > 0 && <IconAction icon={<FolderCog />} label={t("library.manageFiles")} active={managing} onClick={toggleManaging} />}
          <IconAction icon={<ExternalLink />} label="Bangumi" onClick={() => void ipc.openBangumi(anime.id)} />
        </IconActions>
      </MobileActionCard>

      <div className="flex flex-col gap-2.5 px-3 pt-2.5 pb-[calc(1.5rem+env(safe-area-inset-bottom))]">
        <PlayerNotice pb={pb} />
        {next && <NextNotice next={next} />}

        {managing ? (
          <Block>
            <FileList files={pb.list} action={<ManageToggle pb={pb} managing={managing} onManage={toggleManaging} />} />
          </Block>
        ) : tiles.length > 0 ? (
          <Block>
            <BlockHead title={t("player.episodes")} note={episodesNote} onClick={() => setSheet("episodes")} />
            <EpisodeStrip>{tiles.map(card)}</EpisodeStrip>
          </Block>
        ) : others.length > 0 ? (
          <Block>
            <OtherFiles title={t("anime.episodes")} files={others} pb={pb} action={<ManageToggle pb={pb} managing={managing} onManage={toggleManaging} />} />
          </Block>
        ) : null}

        {(anime.summary || tags.length > 0) && (
          <Block className="flex flex-col gap-2.5">
            <h2 className="text-base font-bold">{t("anime.summary")}</h2>
            {anime.summary && <Summary text={anime.summary} />}
            {tags.length > 0 && (
              <div className="flex flex-wrap gap-1.5">
                {tags.map((tag) => (
                  <span key={tag} className="rounded bg-surface-3/80 px-2 py-0.5 text-xs text-fg-muted">
                    {tag}
                  </span>
                ))}
              </div>
            )}
          </Block>
        )}

        {(sub || pb.list.length > 0) && (
          <Block className="overflow-hidden p-0">
            {sub && <Cell label={t("subscription.settings")} value={needsDownloadRange(sub) ? t("subscription.rangePending") : [groupValue, subtitleValue].filter(Boolean).join(" · ")} onClick={() => setSheet("settings")} />}
            {sub && <Cell label={t("subscription.releases")} dot={!!sub.lastError} value={sub.lastError ? t("subscription.hasError") : sub.groupName ?? t("anime.auto")} onClick={() => setSheet("releases")} />}
            {pb.list.length > 0 && <Cell label={t("anime.files")} value={`${t("anime.downloadedStat", { count: present.length })} · ${formatBytes(size)}`} onClick={toggleManaging} />}
          </Block>
        )}
      </div>

      {tiles.length > 0 && (
        <EpisodesSheet
          open={sheet === "episodes"}
          onOpenChange={(v) => !v && setSheet(null)}
          description={episodesNote || undefined}
          count={tiles.length}
          renderCard={(i) => card(tiles[i]!)}
          onManage={pb.list.length ? manage : undefined}
          footer={others.length > 0 ? <OtherFiles title={t("library.otherFiles")} files={others} pb={pb} /> : undefined}
        />
      )}
      <EpisodeSheet
        open={!!detailTile}
        onOpenChange={(v) => !v && setDetail(null)}
        title={detailTile ? [t("anime.episodeN", { n: detailTile.n }), detailTile.e.nameCn || detailTile.e.name].filter(Boolean).join(" · ") : ""}
        airdate={detailTile?.e.airdate}
        aired={!!detailTile?.aired}
        found={!!detailTile && (sub?.selectedEpisodes ?? []).includes(detailTile.key)}
        file={detailTile?.file}
        pb={pb}
      />
      {sub && (
        <>
          <Sheet open={sheet === "settings"} onOpenChange={(v) => !v && setSheet(null)} title={t("subscription.settings")} description={t("subscription.settingsHint")}>
            <SubscriptionSettingsFields sub={sub} />
          </Sheet>
          <Sheet open={sheet === "releases"} onOpenChange={(v) => !v && setSheet(null)} title={t("subscription.releases")}>
            <SubscriptionPanel subscription={sub} withSettings={false} bare />
          </Sheet>
        </>
      )}
    </MobileHeroPage>
  );
}

/** 下一集提醒条（浅橙底）：第 N 集 周 X HH:MM 更新 · 还有多久 */
function NextNotice({ next }: { next: NonNullable<ReturnType<typeof nextEpisode>> }) {
  const { t } = useTranslation();
  const now = useNow();
  const left = next.at.getTime() - now.getTime();
  const when = left >= 86_400_000 ? t("anime.inDays", { count: Math.ceil(left / 86_400_000) }) : t("anime.inHours", { count: Math.max(1, Math.ceil(left / 3_600_000)) });
  return (
    <div role="status" className="flex items-center gap-2 rounded-lg bg-[#fff4ec] px-3 py-2.5 text-[13.5px] text-[#c8561b] dark:bg-warning/10 dark:text-warning">
      <Bell className="size-4 shrink-0" />
      <span className="min-w-0 truncate">
        <b className="font-semibold">{t("anime.nextNotice", { n: next.n, weekday: t(`schedule.weekday.${next.weekday}` as "schedule.weekday.1"), time: next.time })}</b> · {when}
      </span>
    </div>
  );
}
