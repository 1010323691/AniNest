import { useEffect, useMemo, useRef, useState } from "react";
import { ArrowDownWideNarrow, ArrowUpNarrowWide, Check, ExternalLink, LayoutGrid, List, Play, Star } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import type { AnimeDetail, Episode } from "@/types/anime";
import type { PlayerItem } from "./player-catalog";
import type { MediaFile } from "@/types/library";
import { FollowButton } from "@/components/anime/follow-button";
import { Button } from "@/components/ui/button";
import { ipc } from "@/services/ipc";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import { fileName } from "./episodes";
import { timeOf } from "./shelf";

/** page：标准；theater：宽屏；immersive：网页全屏（只在本次有效，不记住） */
export type PlayerLayout = "page" | "theater" | "immersive";
type SavedLayout = Exclude<PlayerLayout, "immersive">;
const LAYOUT_KEY = "aninest.playerLayout";

/** 是否宽屏只是本机偏好：存在浏览器里，读写失败（隐私模式等）时退回标准 */
export function usePlayerLayout(): [SavedLayout, (l: SavedLayout) => void] {
  const [layout, setLayout] = useState<SavedLayout>(() => {
    try {
      return localStorage.getItem(LAYOUT_KEY) === "theater" ? "theater" : "page";
    } catch {
      return "page";
    }
  });
  const change = (l: SavedLayout) => {
    setLayout(l);
    try {
      localStorage.setItem(LAYOUT_KEY, l);
    } catch {
      /* 只影响下次打开时的默认布局 */
    }
  };
  return [layout, change];
}

/** 选集里的一格：有文件的集可以播放；番剧信息里有、媒体库里没有的集显示为未下载 */
export interface EpisodeSlot {
  key: string;
  ep: number | null;
  label: string;
  name: string;
  file: PlayerItem | null;
}

const NEW_WITHIN = 3 * 86400_000;
/** 与最早一集相隔不到一天入库的算同一批（整季一起下载），不标「新」 */
const SAME_BATCH = 86400_000;
const RANGE = 50;

/**
 * 哪些集要标「新」：3 天内入库、还没播过，并且比最早入库的一集晚一天以上。
 * 整季一起下载时一集都不标，只有之后陆续更新的集才标，「新」才有区分度。
 */
export function freshIds(slots: EpisodeSlot[]): Set<number | string> {
  const files = slots.flatMap((s) => (s.file && !("episodeRef" in s.file) ? [s.file] : []));
  const added = files.map((f) => timeOf(f.addedAt)).filter((time) => time > 0);
  if (!added.length) return new Set();
  const first = Math.min(...added);
  const now = Date.now();
  return new Set(
    files
      .filter((f) => {
        const at = timeOf(f.addedAt);
        return !f.playedAt && now - at < NEW_WITHIN && at - first > SAME_BATCH;
      })
      .map((f) => f.id),
  );
}

function clock(t: number): string {
  const s = Math.max(0, Math.floor(t));
  const h = Math.floor(s / 3600);
  const mm = String(Math.floor(s / 60) % 60).padStart(2, "0");
  const ss = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

export function episodeSlots(files: MediaFile[], detail: AnimeDetail | undefined): EpisodeSlot[] {
  const byEp = new Map<number, MediaFile>();
  const extra: MediaFile[] = [];
  for (const f of files) {
    if (f.missing) continue;
    if (f.episode != null && !byEp.has(f.episode)) byEp.set(f.episode, f);
    else extra.push(f);
  }
  const named = new Map<number, Episode>();
  for (const e of detail?.episodes ?? []) if (e.ep != null) named.set(e.ep, e);
  const eps = new Set<number>([...byEp.keys(), ...named.keys()]);
  const slots: EpisodeSlot[] = [...eps]
    .sort((a, b) => a - b)
    .map((ep) => {
      const e = named.get(ep);
      return { key: `ep-${ep}`, ep, label: String(ep), name: e?.nameCn || e?.name || "", file: byEp.get(ep) ?? null };
    });
  for (const f of extra) slots.push({ key: `file-${f.id}`, ep: f.episode, label: f.episode != null ? String(f.episode) : "SP", name: fileName(f), file: f });
  return slots;
}

function progressOf(f: PlayerItem | null): number {
  if (!f || f.finished || !f.position || !f.duration) return 0;
  return Math.min(1, f.position / f.duration);
}

/** 正在播放那一集的音柱：暂停时静止 */
function EqBars({ playing }: { playing: boolean }) {
  return (
    <span aria-hidden className="flex h-[11px] items-end gap-[2px]">
      {[0, 0.2, 0.4].map((d) => (
        <span
          key={d}
          className={cn("h-full w-[2px] origin-bottom rounded-full bg-current", playing ? "animate-[eq_0.9s_ease-in-out_infinite] motion-reduce:animate-none" : "scale-y-[0.55]")}
          style={playing ? { animationDelay: `${d}s` } : undefined}
        />
      ))}
    </span>
  );
}

interface EpisodePanelProps {
  slots: EpisodeSlot[];
  currentId: number | string;
  /** 当前集是否在播放（音柱是否跳动） */
  playing: boolean;
  onPlay: (file: PlayerItem) => void;
  className?: string;
  /** 面板内选集区域的最大高度（超出滚动） */
  listClassName?: string;
}

/**
 * 选集面板：网格 / 列表两种视图，可倒序；超过 50 集按 50 集一页分段。
 * 状态只用一种强调：当前集实心强调色；已看的集变淡、只留描边和小勾；看到一半的集底部显示进度；新入库的集一个小圆点。
 */
export function EpisodePanel({ slots, currentId, playing, onPlay, className, listClassName }: EpisodePanelProps) {
  const { t } = useTranslation();
  const [mode, setMode] = useState<"grid" | "list">("grid");
  const [desc, setDesc] = useState(false);
  const ranges = useMemo(() => {
    const out: { from: number; to: number }[] = [];
    for (let i = 0; i < slots.length; i += RANGE) out.push({ from: i, to: Math.min(slots.length, i + RANGE) });
    return out;
  }, [slots]);
  const fresh = useMemo(() => freshIds(slots), [slots]);
  const currentIndex = slots.findIndex((s) => s.file?.id === currentId);
  const [range, setRange] = useState(0);
  useEffect(() => {
    if (currentIndex >= 0) setRange(Math.floor(currentIndex / RANGE));
  }, [currentIndex]);
  const page = ranges[range] ?? ranges[0];
  const visible = page ? slots.slice(page.from, page.to) : [];
  if (desc) visible.reverse();
  const watched = slots.filter((s) => s.file?.finished).length;
  // 打开、换集、翻页、切换视图后把当前集滚到选集区中间（只滚选集区，不带动整页）
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const c = list.current;
    const el = c?.querySelector<HTMLElement>('[aria-current="true"]');
    if (!c || !el) return;
    const top = el.getBoundingClientRect().top - c.getBoundingClientRect().top;
    c.scrollTop += top - (c.clientHeight - el.offsetHeight) / 2;
  }, [currentId, range, mode, desc, slots.length]);

  const seg = (on: boolean) => cn("flex h-7 w-8 items-center justify-center rounded-md transition-colors [&_svg]:size-[15px] mobile:h-9 mobile:w-10", on ? "bg-surface text-fg shadow-[0_1px_2px_rgb(0_0_0/0.14)]" : "text-fg-subtle hover:text-fg");
  const status = (s: EpisodeSlot, active: boolean) => {
    if (!s.file) return t("player.notDownloaded");
    if (active) return t("player.nowPlaying");
    if (s.file.finished) return t("player.watched");
    if (progressOf(s.file) > 0 && s.file.position) return t("player.watchedAt", { time: clock(s.file.position) });
    return "";
  };

  return (
    <section className={cn("rounded-xl bg-surface shadow-card", className)} aria-label={t("player.episodes")}>
      <header className="flex shrink-0 items-center gap-2 px-4 pt-4">
        <div className="flex min-w-0 flex-1 items-baseline gap-2">
          <h3 className="text-base leading-6 font-semibold text-fg">{t("player.episodes")}</h3>
          <span className="text-[13px] text-fg-muted tabular-nums">{t("player.watchedOf", { n: watched, total: slots.length })}</span>
        </div>
        <div role="group" className="flex gap-0.5 rounded-lg bg-surface-3 p-0.5">
          <button aria-label={t("player.gridMode")} title={t("player.gridMode")} aria-pressed={mode === "grid"} className={seg(mode === "grid")} onClick={() => setMode("grid")}>
            <LayoutGrid />
          </button>
          <button aria-label={t("player.listMode")} title={t("player.listMode")} aria-pressed={mode === "list"} className={seg(mode === "list")} onClick={() => setMode("list")}>
            <List />
          </button>
        </div>
        <button
          aria-label={t(desc ? "player.orderAsc" : "player.orderDesc")}
          title={t(desc ? "player.orderAsc" : "player.orderDesc")}
          className="flex size-8 items-center justify-center rounded-lg text-fg-muted transition-colors hover:bg-surface-3 hover:text-fg mobile:size-10"
          onClick={() => setDesc(!desc)}
        >
          {desc ? <ArrowUpNarrowWide className="size-4" /> : <ArrowDownWideNarrow className="size-4" />}
        </button>
      </header>
      {/* 已看进度 */}
      <div aria-hidden className="mx-4 mt-3 h-1 shrink-0 overflow-hidden rounded-full bg-surface-3">
        <div className="h-full rounded-full bg-accent transition-[width] duration-300" style={{ width: `${slots.length ? (watched / slots.length) * 100 : 0}%` }} />
      </div>
      {ranges.length > 1 && (
        <nav className="flex shrink-0 gap-1 overflow-x-auto px-3 pt-2 text-xs [scrollbar-width:none]">
          {ranges.map((r, i) => (
            <button key={r.from} className={cn("shrink-0 rounded-md px-2 py-1 transition-colors", i === range ? "bg-accent-soft font-medium text-accent" : "text-fg-muted hover:text-fg")} onClick={() => setRange(i)}>
              {slots[r.from]?.label}–{slots[r.to - 1]?.label}
            </button>
          ))}
        </nav>
      )}
      <div
        ref={list}
        className={cn(
          "overflow-y-auto px-4 pt-3 pb-4 [&::-webkit-scrollbar]:w-1 [&::-webkit-scrollbar-thumb]:rounded-full [&::-webkit-scrollbar-thumb]:bg-border-strong [&::-webkit-scrollbar-track]:bg-transparent",
          mode === "list" && "px-2",
          listClassName,
        )}
      >
        {mode === "grid" ? (
          // 格子按面板宽度自动排列：最窄 44px，350px 侧栏 6 列、411px 侧栏 7 列
          <ul className="grid grid-cols-[repeat(auto-fill,minmax(44px,1fr))] gap-2">
            {visible.map((s) => {
              const active = s.file?.id === currentId;
              const isNew = !!s.file && !active && fresh.has(s.file.id);
              const p = progressOf(s.file);
              return (
                <li key={s.key}>
                  <button
                    disabled={!s.file}
                    aria-current={active ? "true" : undefined}
                    aria-label={[t("anime.episodeN", { n: s.label }), s.name, status(s, active), isNew ? t("player.badgeNew") : ""].filter(Boolean).join(" · ")}
                    title={[t("anime.episodeN", { n: s.label }), s.name, s.file ? "" : t("player.notDownloaded")].filter(Boolean).join(" · ")}
                    onClick={() => s.file && !active && onPlay(s.file)}
                    className={cn(
                      "relative flex h-11 w-full items-center justify-center gap-1.5 rounded-lg text-[15px] font-semibold tabular-nums transition-[background-color,box-shadow,color] duration-150",
                      active
                        ? "bg-accent text-accent-fg"
                        : s.file
                          ? s.file.finished
                            ? "text-fg-subtle shadow-[inset_0_0_0_1px_var(--color-border-strong)] hover:text-accent hover:shadow-[inset_0_0_0_1.5px_var(--color-accent)]"
                            : "bg-surface-3 text-fg hover:text-accent hover:shadow-[inset_0_0_0_1.5px_var(--color-accent)]"
                          : "cursor-not-allowed border border-dashed border-border-strong text-fg-subtle/60",
                    )}
                  >
                    {active && <EqBars playing={playing} />}
                    {s.label}
                    {isNew && <span aria-hidden className="absolute top-1.5 right-1.5 size-1.5 rounded-full bg-accent" />}
                    {s.file?.finished && !active && <Check aria-hidden className="absolute top-1 right-1 size-2.5 stroke-[3.5] text-success" />}
                    {p > 0 && !active && (
                      <span aria-hidden className="absolute inset-x-[7px] bottom-[5px] h-[3px] overflow-hidden rounded-full bg-fg-subtle/25">
                        <span className="block h-full rounded-full bg-accent" style={{ width: `${p * 100}%` }} />
                      </span>
                    )}
                  </button>
                </li>
              );
            })}
          </ul>
        ) : (
          <ul className="flex flex-col gap-0.5">
            {visible.map((s) => {
              const active = s.file?.id === currentId;
              const isNew = !!s.file && !active && fresh.has(s.file.id);
              return (
                <li key={s.key}>
                  <button
                    disabled={!s.file}
                    aria-current={active ? "true" : undefined}
                    onClick={() => s.file && !active && onPlay(s.file)}
                    className={cn(
                      "group/ep flex h-11 w-full items-center gap-3 rounded-lg px-3 text-left text-[13px] transition-colors duration-150",
                      active ? "bg-accent-soft font-medium text-accent" : s.file ? cn("cursor-pointer hover:bg-surface-3", s.file.finished ? "text-fg-subtle" : "text-fg") : "cursor-not-allowed text-fg-subtle/60",
                    )}
                  >
                    <span className="w-7 shrink-0 text-sm font-semibold tabular-nums">{s.label}</span>
                    <span className={cn("min-w-0 flex-1 truncate", !active && s.file && "group-hover/ep:text-accent")}>{s.name || (s.file ? fileName(s.file) : "")}</span>
                    {isNew && <span aria-label={t("player.badgeNew")} className="size-1.5 shrink-0 rounded-full bg-accent" />}
                    <span className={cn("shrink-0 text-xs tabular-nums", !active && "text-fg-subtle", !active && s.file && "group-hover/ep:hidden")}>{active ? <EqBars playing={playing} /> : status(s, active)}</span>
                    {!active && s.file && <Play aria-hidden className="hidden size-3.5 shrink-0 fill-current text-accent group-hover/ep:block" />}
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </section>
  );
}

/** 播放器下方的当前集标题：播放状态 + 第几集 · 集名，右侧「标记已看」 */
export function NowPlaying({ file, slots, playing, onToggleWatched }: { onToggleWatched: () => void; file: PlayerItem; slots: EpisodeSlot[]; playing: boolean }) {
  const { t } = useTranslation();
  const slot = slots.find((s) => s.file?.id === file.id);
  // 播放中的文件对象不随列表刷新，已看状态以最新的列表为准
  const finished = !!(slot?.file ?? file).finished;
  const title = [file.episode != null ? t("anime.episodeN", { n: slot?.label ?? file.episode }) : null, slot?.name || (file.episode == null ? fileName(file) : null)].filter(Boolean).join(" · ");
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-3">
      <div className="min-w-0 flex-1">
        <p className="text-xs font-semibold tracking-wide text-accent">{t(playing ? "player.nowPlaying" : "player.pausedState")}</p>
        <h2 className="mt-0.5 truncate text-xl leading-7 font-bold text-fg">{title || file.title}</h2>
      </div>
      <Button
        variant={finished ? "secondary" : "outline"}
        className={cn("h-10 rounded-lg", finished && "bg-accent-soft text-accent hover:bg-accent-soft")}
        aria-pressed={finished}
        onClick={onToggleWatched}
      >
        <Check />
        {t(finished ? "player.markedWatched" : "player.markWatched")}
      </Button>
    </div>
  );
}

const MONTH_TAG = /^\d{4}年\d{1,2}月$/;

/** 番剧信息卡：封面 + 标题与评分 + 放送与下载情况 + 追番 / Bangumi + 标签 + 简介（默认两行，可展开） */
export function MediaInfo({ file, detail, slots }: { file: PlayerItem; detail: AnimeDetail | undefined; slots: EpisodeSlot[] }) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const title = detail?.nameCn || detail?.name || file.title;
  const downloaded = slots.filter((s) => s.file && !("episodeRef" in s.file)).length;
  const total = detail?.eps ?? null;
  const complete = !!total && downloaded >= total;
  // 与标题、放送年月重复的标签不再显示
  const tags = (detail?.tags ?? []).filter((tag) => tag !== title && tag !== detail?.name && tag !== detail?.nameCn && !MONTH_TAG.test(tag)).slice(0, 6);
  return (
    <section className="flex gap-5 rounded-xl bg-surface p-5 shadow-card mobile:gap-3.5 mobile:p-4">
      <div className="h-[158px] w-28 shrink-0 overflow-hidden rounded-lg bg-surface-3 mobile:h-[104px] mobile:w-[74px]">{detail?.cover && <img src={detail.cover} alt={title} className="size-full object-cover" />}</div>
      <div className="flex min-w-0 flex-1 flex-col gap-2.5">
        <div className="flex flex-wrap items-baseline gap-x-3 gap-y-0.5">
          <h1 className="min-w-0 text-[22px] leading-tight font-bold text-fg mobile:text-lg">{title}</h1>
          {detail?.name && detail.name !== title && <span className="min-w-0 truncate text-[13px] text-fg-subtle">{detail.name}</span>}
          {!!detail?.score && (
            <span className="ml-auto flex shrink-0 items-baseline gap-1.5">
              <Star aria-hidden className="size-4 self-center fill-[#e8a200] text-[#e8a200]" />
              <span className="text-xl leading-tight font-bold text-fg tabular-nums">{detail.score.toFixed(1)}</span>
              <span className="text-xs text-fg-subtle">{t("player.scoreLabel")}</span>
            </span>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-x-3.5 gap-y-2 text-[13px] text-fg-muted">
          {detail?.airDate && <span className="tabular-nums">{detail.airDate.slice(0, 7).replace("-", ".")}</span>}
          <span className={cn("flex items-center gap-1 tabular-nums", complete && "font-semibold text-success")}>
            {complete && <Check aria-hidden className="size-3.5 stroke-[2.6]" />}
            {total ? t("player.downloadedOf", { n: downloaded, total }) : t("player.downloadedN", { n: downloaded })}
          </span>
          {detail && (
            <span className="ml-auto flex flex-wrap gap-2 mobile:ml-0 mobile:w-full">
              <FollowButton anime={detail} followed={!!detail.subscription} size="sm" variant="outline" className="h-9 rounded-lg mobile:h-10" />
              <Button variant="outline" size="sm" className="h-9 rounded-lg mobile:h-10" onClick={() => void ipc.openBangumi(detail.id).catch((e: AppError) => toast.error(t("common.errorTitle"), e.message))}>
                {t("player.openBangumi")}
                <ExternalLink />
              </Button>
            </span>
          )}
        </div>
        {tags.length > 0 && (
          <div className="flex flex-wrap gap-1.5">
            {tags.map((tag) => (
              <span key={tag} className="rounded-md bg-surface-3 px-2.5 py-0.5 text-xs text-fg-muted">
                {tag}
              </span>
            ))}
          </div>
        )}
        {detail?.summary && (
          <div className="text-[13.5px] leading-[1.7] text-fg-muted mobile:text-sm">
            <p className={cn("whitespace-pre-line", !expanded && "line-clamp-2")}>{detail.summary}</p>
            <button className="mt-0.5 text-[13px] font-semibold text-accent hover:text-accent-hover" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
              {t(expanded ? "player.collapse" : "player.expand")}
            </button>
          </div>
        )}
      </div>
    </section>
  );
}
