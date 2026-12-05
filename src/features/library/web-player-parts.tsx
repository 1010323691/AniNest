import { useEffect, useMemo, useRef, useState } from "react";
import { ArrowDownWideNarrow, ArrowUpNarrowWide, Check, LayoutGrid, List, Play } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import type { AnimeDetail, Episode } from "@/types/anime";
import type { MediaFile } from "@/types/library";
import { fileName } from "./episodes";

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
  file: MediaFile | null;
}

const NEW_WITHIN = 3 * 86400_000;
const RANGE = 50;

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

function progressOf(f: MediaFile | null): number {
  if (!f || f.finished || !f.position || !f.duration) return 0;
  return Math.min(1, f.position / f.duration);
}

interface EpisodePanelProps {
  slots: EpisodeSlot[];
  currentId: number;
  onPlay: (file: MediaFile) => void;
  className?: string;
  /** 面板内选集区域的最大高度（超出滚动） */
  listClassName?: string;
}

/** 选集面板：网格（5 列方块）/ 列表两种视图，可倒序；超过 50 集按 50 集一页分段 */
export function EpisodePanel({ slots, currentId, onPlay, className, listClassName }: EpisodePanelProps) {
  const { t } = useTranslation();
  const [mode, setMode] = useState<"grid" | "list">("grid");
  const [desc, setDesc] = useState(false);
  const ranges = useMemo(() => {
    const out: { from: number; to: number }[] = [];
    for (let i = 0; i < slots.length; i += RANGE) out.push({ from: i, to: Math.min(slots.length, i + RANGE) });
    return out;
  }, [slots]);
  const currentIndex = slots.findIndex((s) => s.file?.id === currentId);
  const [range, setRange] = useState(0);
  useEffect(() => {
    if (currentIndex >= 0) setRange(Math.floor(currentIndex / RANGE));
  }, [currentIndex]);
  const page = ranges[range] ?? ranges[0];
  const visible = page ? slots.slice(page.from, page.to) : [];
  if (desc) visible.reverse();
  const watched = slots.filter((s) => s.file?.finished).length;
  const now = Date.now();
  // 打开、换集、翻页、切换视图后把当前集滚到选集区中间（只滚选集区，不带动整页）
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const c = list.current;
    const el = c?.querySelector<HTMLElement>('[aria-current="true"]');
    if (!c || !el) return;
    const top = el.getBoundingClientRect().top - c.getBoundingClientRect().top;
    c.scrollTop += top - (c.clientHeight - el.offsetHeight) / 2;
  }, [currentId, range, mode, desc, slots.length]);

  return (
    <section className={cn("rounded-lg bg-surface-3", className)} aria-label={t("player.episodes")}>
      {/* 标题与计数按基线对齐；右侧图标的可见边缘与选集方块右缘对齐（方块右缘距面板 14px，按钮内留白 5px） */}
      <header className="flex h-[52px] shrink-0 items-center gap-0.5 pt-1 pr-[9px] pl-4">
        <div className="flex min-w-0 flex-1 items-baseline gap-2">
          <h3 className="text-[15px] leading-6 font-semibold text-fg">{t("player.episodes")}</h3>
          <span className="text-[13px] text-fg-muted tabular-nums">{t("player.watchedOf", { n: watched, total: slots.length })}</span>
        </div>
        <button
          aria-label={t(mode === "grid" ? "player.listMode" : "player.gridMode")}
          title={t(mode === "grid" ? "player.listMode" : "player.gridMode")}
          className="flex size-7 items-center justify-center rounded-md text-fg-muted hover:bg-surface hover:text-fg"
          onClick={() => setMode(mode === "grid" ? "list" : "grid")}
        >
          {mode === "grid" ? <List className="size-[18px]" /> : <LayoutGrid className="size-[18px]" />}
        </button>
        <button
          aria-label={t(desc ? "player.orderAsc" : "player.orderDesc")}
          title={t(desc ? "player.orderAsc" : "player.orderDesc")}
          className="flex size-7 items-center justify-center rounded-md text-fg-muted hover:bg-surface hover:text-fg"
          onClick={() => setDesc(!desc)}
        >
          {desc ? <ArrowUpNarrowWide className="size-[18px]" /> : <ArrowDownWideNarrow className="size-[18px]" />}
        </button>
      </header>
      {ranges.length > 1 && (
        <nav className="flex gap-4 overflow-x-auto px-4 pb-2 text-xs">
          {ranges.map((r, i) => (
            <button key={r.from} className={cn("shrink-0 py-1 text-fg-muted hover:text-fg", i === range && "font-medium text-fg")} onClick={() => setRange(i)}>
              {slots[r.from]?.label}–{slots[r.to - 1]?.label}
            </button>
          ))}
        </nav>
      )}
      {/* 选集区尺寸与 B 站一致：内边距 6/10/2/16px，4px 细滚动条；411px 侧栏内容宽 381（6 列、间距 9px），350px 侧栏 5 列 */}
      <div
        ref={list}
        className={cn(
          "overflow-y-auto pt-1.5 pr-2.5 pb-4 pl-4 [&::-webkit-scrollbar]:w-1 [&::-webkit-scrollbar-thumb]:rounded-full [&::-webkit-scrollbar-thumb]:bg-border-strong [&::-webkit-scrollbar-track]:bg-transparent",
          listClassName,
        )}
      >
        {mode === "grid" ? (
          <ul className="grid grid-cols-[repeat(auto-fill,56px)] justify-between gap-y-[9px]">
            {/* 与 B 站一致：56px 方块按面板宽度自动排列（350px 侧栏 5 列、411px 侧栏 6 列），两端对齐，行距 9px */}
            {visible.map((s) => {
              const active = s.file?.id === currentId;
              const isNew = !!s.file && !s.file.playedAt && now - Date.parse(s.file.addedAt) < NEW_WITHIN;
              const p = progressOf(s.file);
              return (
                <li key={s.key}>
                  <button
                    disabled={!s.file}
                    aria-current={active ? "true" : undefined}
                    title={[t("anime.episodeN", { n: s.label }), s.name, s.file ? "" : t("player.notDownloaded")].filter(Boolean).join(" · ")}
                    onClick={() => s.file && !active && onPlay(s.file)}
                    // 悬停（B 站实测）：1px 边框、文字变强调色，底色变强调色浅底；边框平时就在（透明），悬停不会位移；无过渡
                    className={cn(
                      "relative flex size-14 items-center justify-center rounded-md border text-base tabular-nums",
                      active
                        ? "border-accent bg-accent text-accent-fg"
                        : s.file
                          ? cn("border-transparent bg-surface hover:border-accent hover:bg-accent-soft hover:text-accent", s.file.finished ? "text-fg-subtle" : "text-fg")
                          : "cursor-not-allowed border-dashed border-border-strong text-fg-subtle/60",
                    )}
                  >
                    {s.label}
                    {isNew && !active && <span className="absolute -top-px -right-px rounded-tr-md rounded-bl-md bg-accent px-1 text-[11px] leading-[17px] text-accent-fg">{t("player.badgeNew")}</span>}
                    {s.file?.finished && !active && <Check className="absolute top-1 right-1 size-3 text-success" />}
                    {p > 0 && !active && (
                      <span className="absolute inset-x-0 bottom-0 h-[3px] overflow-hidden rounded-b-[5px] bg-accent-soft">
                        <span className="block h-full bg-accent" style={{ width: `${p * 100}%` }} />
                      </span>
                    )}
                  </button>
                </li>
              );
            })}
          </ul>
        ) : (
          <ul className="flex flex-col gap-1">
            {visible.map((s) => {
              const active = s.file?.id === currentId;
              const p = progressOf(s.file);
              return (
                <li key={s.key}>
                  <button
                    disabled={!s.file}
                    aria-current={active ? "true" : undefined}
                    onClick={() => s.file && !active && onPlay(s.file)}
                    className={cn(
                      "group/ep flex h-11 w-full items-center gap-3 rounded-md px-3 text-left text-[13px] transition-colors duration-150",
                      active ? "bg-accent-soft text-accent" : s.file ? "cursor-pointer hover:bg-surface hover:shadow-[0_1px_2px_rgb(0_0_0/0.04)]" : "cursor-not-allowed text-fg-subtle/60",
                    )}
                  >
                    <span className={cn("w-7 shrink-0 text-sm tabular-nums transition-colors duration-150", !active && (s.file?.finished ? "text-fg-subtle" : "text-fg"), !active && s.file && "group-hover/ep:text-accent")}>{s.label}</span>
                    {/* 悬停：行底变成白色卡片、集号和标题变强调色，右侧状态换成播放图标；与网格方块的悬停反馈一致 */}
                    <span className={cn("min-w-0 flex-1 truncate transition-colors duration-150", !active && "text-fg-muted", !active && s.file && "group-hover/ep:text-accent")}>{s.name || (s.file ? fileName(s.file) : "")}</span>
                    <span className={cn("shrink-0 text-xs text-fg-subtle tabular-nums", !active && s.file && "group-hover/ep:hidden")}>
                      {!s.file ? t("player.notDownloaded") : active ? t("player.nowPlaying") : s.file.finished ? t("player.watched") : p > 0 ? `${Math.round(p * 100)}%` : ""}
                    </span>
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

/** 番剧信息：封面 + 标题 + 统计 + 标签 + 简介（默认两行，可展开） */
export function MediaInfo({ file, detail, slots }: { file: MediaFile; detail: AnimeDetail | undefined; slots: EpisodeSlot[] }) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const title = detail?.nameCn || detail?.name || file.title;
  const downloaded = slots.filter((s) => s.file).length;
  const total = detail?.eps ?? null;
  const stats = [
    detail?.score ? t("player.score", { score: detail.score.toFixed(1) }) : null,
    total ? t("player.downloadedOf", { n: downloaded, total }) : t("player.downloadedN", { n: downloaded }),
    detail?.airDate ? detail.airDate.slice(0, 7).replace("-", ".") : null,
  ].filter(Boolean);
  return (
    <div className="flex gap-4 pt-5 pb-2.5">
      <div className="h-[221px] w-[165px] shrink-0 overflow-hidden rounded-md bg-surface-3">
        {detail?.cover && <img src={detail.cover} alt={title} className="size-full object-cover" />}
      </div>
      <div className="min-w-0 flex-1">
        <h2 className="truncate text-lg leading-[25px] font-medium text-fg">{title}</h2>
        {detail?.name && detail.name !== title && <p className="mt-0.5 truncate text-[13px] text-fg-subtle">{detail.name}</p>}
        <p className="mt-2.5 text-sm text-fg-muted">{stats.join(" · ")}</p>
        {!!detail?.tags.length && (
          <div className="mt-3 flex flex-wrap gap-1.5">
            {detail.tags.slice(0, 6).map((tag) => (
              <span key={tag} className="rounded bg-surface-3 px-2 py-0.5 text-xs text-fg-muted">
                {tag}
              </span>
            ))}
          </div>
        )}
        {detail?.summary && (
          <div className="mt-3 text-sm leading-5 text-fg">
            <p className={cn("whitespace-pre-line", !expanded && "line-clamp-3")}>{detail.summary}</p>
            <button className="mt-1 text-[13px] text-accent hover:text-accent-hover" onClick={() => setExpanded(!expanded)}>
              {t(expanded ? "player.collapse" : "player.expand")}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
