import { playbackPaused, togglePlayback } from "../online/stream-sync";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode, type RefObject, type PointerEvent as ReactPointerEvent } from "react";
import { ChevronLeft, Expand, Maximize, Minimize, Pause, Play, RectangleHorizontal, Shrink, SkipBack, SkipForward, Volume1, Volume2, VolumeX } from "lucide-react";
import { useTranslation } from "react-i18next";
import { displayedRate, setPlaybackRate } from "./playback-video";
import { cn } from "@/lib/utils";
import type { PlayerItem } from "./player-catalog";
import { freshIds, type EpisodeSlot } from "./web-player-parts";
import { CenteredBar } from "./centered-bar";
import { DanmakuSettings } from "../danmaku/danmaku-settings";
import { useDanmakuPrefs } from "../danmaku/danmaku-prefs";
import type { DanmakuMode } from "../danmaku/danmaku-layout";

/**
 * 网页版播放器的悬停控制栏，布局取自 B 站播放器的实测尺寸：
 * - 底部 100px 渐变遮罩；进度条距视频底边 54px，轨道 4px，左右各留 12px，悬停时加粗、显示时间
 * - 下方一行按钮高 22px、每个 36px 宽，图标 80% 白；左：上一集 / 播放 / 下一集 / 时间（12px），
 *   右：字幕、倍速（14px 加粗文字）、音量、宽屏、网页全屏、全屏；网页全屏和全屏时多一个「选集」
 * - 顶部 16px 标题，渐变遮罩；鼠标静止 2 秒（播放中）后淡出，0.2s；隐藏时底边留 2px 进度
 * - 网页全屏 / 全屏时整体放大：按钮 54×43、图标 28px、文字 16px、时间 14px；进度条距底边 98px，按钮行距底边 73px；
 *   多一个「选集」，悬停在按钮上方弹出选集菜单（320px 宽，最高 465px）
 */

export type NextStatus = "nextBuffering" | "nextReady" | null;
export function NextButton({ status, className, onClick }: { status?: NextStatus; className: string; onClick: () => void }) {
  const { t } = useTranslation();
  const hint = status ? t(`probe.${status}`) : t("player.nextEpisode");
  return (
    <button aria-label={t("player.nextEpisode")} aria-description={status ? hint : undefined} title={hint} className={className} onClick={onClick}>
      <span className="relative inline-flex">
        <SkipForward className="fill-current" />
        {status && <span className={cn("absolute -top-0.5 -right-1 size-1.5 rounded-full", status === "nextReady" ? "bg-[#6ee7b7]" : "bg-[#fcd34d]")} />}
      </span>
    </button>
  );
}

const HIDE_AFTER = 2000;
const RATES = [2, 1.5, 1.25, 1, 0.75, 0.5];

export interface SubtitleOption {
  value: string;
  label: string;
}

function fmt(t: number, hours = false): string {
  if (!Number.isFinite(t) || t < 0) t = 0;
  const s = Math.floor(t % 60);
  const m = Math.floor(t / 60) % 60;
  const h = Math.floor(t / 3600);
  const mm = String(m).padStart(2, "0");
  const ss = String(s).padStart(2, "0");
  return h > 0 || hours ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

/** 视频的播放状态（换集时 video 元素会换掉，用 mediaKey 重新订阅） */
function useVideoState(video: RefObject<HTMLVideoElement | null>, mediaKey: unknown) {
  const [s, setS] = useState({ playing: false, time: 0, duration: 0, buffered: 0, volume: 1, muted: false, rate: 1 });
  useEffect(() => {
    const v = video.current;
    if (!v) return;
    const read = () => {
      let buffered = 0;
      for (let i = 0; i < v.buffered.length; i++) if (v.buffered.start(i) <= v.currentTime + 0.5) buffered = Math.max(buffered, v.buffered.end(i));
      setS({ playing: !playbackPaused(v) && !v.ended, time: v.currentTime, duration: Number.isFinite(v.duration) ? v.duration : 0, buffered, volume: v.volume, muted: v.muted, rate: displayedRate(v) });
    };
    const events = ["play", "pause", "ended", "timeupdate", "durationchange", "loadedmetadata", "progress", "volumechange", "ratechange", "seeking"];
    events.forEach((e) => v.addEventListener(e, read));
    read();
    return () => events.forEach((e) => v.removeEventListener(e, read));
  }, [video, mediaKey]);
  return s;
}

/** 控制栏显隐：鼠标在播放区移动时显示，播放中静止 2 秒或移出后隐藏；暂停时只要鼠标在播放区就一直显示 */
export function useControlsVisible(stage: RefObject<HTMLElement | null>, video: RefObject<HTMLVideoElement | null>, mediaKey: unknown): boolean {
  const [active, setActive] = useState(false);
  const [paused, setPaused] = useState(true);
  const inside = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => {
    const el = stage.current;
    const v = video.current;
    if (!el || !v) return;
    const poke = () => {
      inside.current = true;
      setActive(true);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => setActive(false), HIDE_AFTER);
    };
    const leave = () => {
      inside.current = false;
      clearTimeout(timer.current);
      setActive(false);
    };
    const onPlay = () => setPaused(playbackPaused(v));
    el.addEventListener("pointermove", poke);
    el.addEventListener("pointerdown", poke);
    el.addEventListener("pointerleave", leave);
    v.addEventListener("play", onPlay);
    v.addEventListener("pause", onPlay);
    onPlay();
    return () => {
      clearTimeout(timer.current);
      el.removeEventListener("pointermove", poke);
      el.removeEventListener("pointerdown", poke);
      el.removeEventListener("pointerleave", leave);
      v.removeEventListener("play", onPlay);
      v.removeEventListener("pause", onPlay);
    };
  }, [stage, video, mediaKey]);
  return active || (paused && inside.current);
}

/** 在一条轨道上按下并拖动，回调 0–1 的位置 */
function useScrub(onChange: (ratio: number, done: boolean) => void, vertical = false) {
  return useCallback(
    (e: ReactPointerEvent<HTMLElement>) => {
      const el = e.currentTarget;
      const rect = el.getBoundingClientRect();
      const at = (ev: { clientX: number; clientY: number }) => {
        const r = vertical ? 1 - (ev.clientY - rect.top) / rect.height : (ev.clientX - rect.left) / rect.width;
        return Math.min(1, Math.max(0, r));
      };
      el.setPointerCapture(e.pointerId);
      onChange(at(e), false);
      const move = (ev: PointerEvent) => onChange(at(ev), false);
      const up = (ev: PointerEvent) => {
        onChange(at(ev), true);
        el.removeEventListener("pointermove", move);
        el.removeEventListener("pointerup", up);
        el.removeEventListener("pointercancel", up);
      };
      el.addEventListener("pointermove", move);
      el.addEventListener("pointerup", up);
      el.addEventListener("pointercancel", up);
    },
    [onChange, vertical],
  );
}

/** 悬停弹出的小菜单（向上展开），深色半透明底 */
function HoverMenu({ trigger, children, className, panelClassName, gapClassName }: { trigger: ReactNode; children: ReactNode; className?: string; panelClassName?: string; gapClassName?: string }) {
  return (
    <div className={cn("group/menu relative flex h-[22px] items-center", className)}>
      {trigger}
      {/* 透明的桥接区域，鼠标从按钮移到菜单时不会断开 */}
      <div className={cn("invisible absolute bottom-full left-1/2 z-20 -translate-x-1/2 pb-3 opacity-0 transition-opacity duration-200 group-hover/menu:visible group-hover/menu:opacity-100", gapClassName)}>
        <div className={cn("min-w-[70px] overflow-hidden rounded-sm bg-[rgb(21_21_21/0.9)] py-1 text-center text-xs text-white/90", panelClassName)}>{children}</div>
      </div>
    </div>
  );
}

const BTN = "flex h-[22px] w-9 shrink-0 items-center justify-center text-white/80 transition-colors hover:text-white [&_svg]:size-[22px]";
const BTN_BIG = "flex h-8 w-[54px] shrink-0 items-center justify-center text-white/80 transition-colors hover:text-white [&_svg]:size-7";
const TEXT_BTN = "flex h-[22px] shrink-0 items-center justify-center px-1 text-sm font-semibold text-white/80 transition-colors hover:text-white";
const TEXT_BTN_BIG = "flex h-8 shrink-0 items-center justify-center px-1 text-base font-semibold text-white/80 transition-colors hover:text-white";

const EP_RANGE = 50;

/**
 * 网页全屏 / 全屏时的选集菜单（B 站实测）：320px 宽、最高 465px，rgba(20,20,20,.9) 底、2px 圆角；
 * 标题「选集」14px；分段标签 12px（左侧箭头往回翻），当前分段强调色 + 8% 白底；
 * 每集一行 30px，12px 字，当前集前面带 ▶、强调色；打开时当前集滚到可见处
 */
function EpisodeMenu({ slots, currentId, onPlay }: { slots: EpisodeSlot[]; currentId: number | string; onPlay: (f: PlayerItem) => void }) {
  const { t } = useTranslation();
  const ranges = useMemo(() => {
    const out: { from: number; to: number }[] = [];
    for (let i = 0; i < slots.length; i += EP_RANGE) out.push({ from: i, to: Math.min(slots.length, i + EP_RANGE) });
    return out;
  }, [slots]);
  const currentIndex = slots.findIndex((s) => s.file?.id === currentId);
  const [range, setRange] = useState(0);
  useEffect(() => {
    if (currentIndex >= 0) setRange(Math.floor(currentIndex / EP_RANGE));
  }, [currentIndex]);
  const tabs = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  // 当前集、当前分段滚到可见处（菜单常驻 DOM，只是不可见，所以打开时已经就位）
  useEffect(() => {
    const c = list.current;
    const el = c?.querySelector<HTMLElement>('[aria-current="true"]');
    if (c && el) c.scrollTop = el.offsetTop - (c.clientHeight - el.offsetHeight) / 2;
    const tc = tabs.current;
    const tab = tc?.querySelector<HTMLElement>('[aria-selected="true"]');
    if (tc && tab) tc.scrollLeft = tab.offsetLeft - tc.clientWidth + tab.offsetWidth + 8;
  }, [currentId, range, slots.length]);
  const page = ranges[range] ?? ranges[0];
  const visible = page ? slots.slice(page.from, page.to) : [];
  const fresh = useMemo(() => freshIds(slots), [slots]);
  return (
    <div className="flex max-h-[465px] w-80 flex-col overflow-hidden rounded-sm bg-[rgb(20_20_20/0.9)] text-left text-white">
      <header className="h-11 shrink-0 px-4 pt-3 text-sm font-medium">{t("player.episodes")}</header>
      {ranges.length > 1 && (
        <div className="flex h-[27px] shrink-0 items-start pr-2">
          <button aria-label={t("player.prevRanges")} className="flex h-[21px] shrink-0 items-center pr-1 pl-4 text-white/90 hover:text-white" onClick={() => tabs.current?.scrollBy({ left: -160, behavior: "smooth" })}>
            <ChevronLeft className="size-4" />
          </button>
          <div ref={tabs} role="tablist" className="relative flex min-w-0 flex-1 gap-1 overflow-x-auto [scrollbar-width:none]">
            {ranges.map((r, i) => (
              <button
                key={r.from}
                role="tab"
                aria-selected={i === range}
                className={cn("h-[21px] shrink-0 rounded px-1 text-xs whitespace-nowrap transition-colors", i === range ? "bg-white/[0.08] font-medium text-accent" : "text-[#9499a0] hover:text-white")}
                onClick={() => setRange(i)}
              >
                {slots[r.from]?.label}–{slots[r.to - 1]?.label}
              </button>
            ))}
          </div>
        </div>
      )}
      <div ref={list} className="relative min-h-0 flex-1 overflow-y-auto pb-2">
        {visible.map((s) => {
          const active = s.file?.id === currentId;
          const isNew = !!s.file && fresh.has(s.file.id);
          return (
            <button
              key={s.key}
              disabled={!s.file}
              aria-current={active ? "true" : undefined}
              className={cn(
                "flex h-[30px] w-full items-center gap-2 pr-3 pl-4 text-xs font-medium transition-colors",
                active ? "text-accent" : s.file ? cn("hover:text-accent", s.file.finished ? "text-white/60" : "text-white") : "cursor-not-allowed text-white/35",
              )}
              onClick={() => s.file && !active && onPlay(s.file)}
            >
              {active && <Play className="size-3 shrink-0 fill-current" />}
              <span className="min-w-0 flex-1 truncate text-left">
                {t("anime.episodeN", { n: s.label })}
                {s.name && <span className="ml-1.5">{s.name}</span>}
              </span>
              {!s.file ? (
                <span className="shrink-0 rounded-sm bg-white/15 px-1 text-[11px] leading-[18px] text-white/70">{t("player.notDownloaded")}</span>
              ) : isNew ? (
                <span className="shrink-0 rounded-sm bg-accent px-1 text-[11px] leading-[18px] text-accent-fg">{t("player.badgeNew")}</span>
              ) : s.file.finished && !active ? (
                <span className="shrink-0 text-[11px] text-white/45">{t("player.watched")}</span>
              ) : null}
            </button>
          );
        })}
      </div>
    </div>
  );
}

interface PlayerControlsProps {
  video: RefObject<HTMLVideoElement | null>;
  mediaKey: unknown;
  visible: boolean;
  title: string;
  /** 小窗：只留进度和播放按钮 */
  compact?: boolean;
  onPrev?: () => void;
  onNext?: () => void;
  nextStatus?: NextStatus;
  subtitles: SubtitleOption[];
  subtitle: string;
  onSubtitle: (v: string) => void;
  theater: boolean | null;
  onTheater: () => void;
  webFull: boolean;
  onWebFull: () => void;
  fullscreen: boolean;
  onFullscreen: (() => void) | null;
  episodes: EpisodeSlot[];
  currentId: number | string;
  onChangeSource?: () => void;
  onPlayEpisode: (f: PlayerItem) => void;
  /** 片头、片尾区间（秒），在进度条上标出分界 */
  marks?: [number, number][];
  /** 有番剧信息时显示弹幕设置 */
  danmaku?: boolean;
  /** 发弹幕；成功返回 true */
  onSendDanmaku?: (text: string, mode: DanmakuMode, color: number) => Promise<boolean>;
  /** 弹幕输入框单独占一行时，工具栏增高多少 */
  onDanmakuRow?: (height: number) => void;
}

/** 控制栏里的发弹幕输入框：回车发送，发出后清空；输入时控制栏不自动隐藏 */
function DanmakuInput({ big, onSend, onTyping }: { big: boolean; onSend: (text: string, mode: DanmakuMode, color: number) => Promise<boolean>; onTyping: (typing: boolean) => void }) {
  const { t } = useTranslation();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    const value = text.trim();
    if (!value || busy) return;
    setBusy(true);
    const ok = await onSend(value, 1, 0xffffff);
    setBusy(false);
    if (ok) setText("");
  };
  return (
    <form
      className={cn("flex min-w-0 flex-1 items-center overflow-hidden rounded-full bg-white/15 focus-within:bg-white/25",
        // 单独一行时离底部遮罩远，亮画面上要自带深底
        "group-data-[danmaku-slot=stacked]/slot:bg-black/55", big ? "h-8" : "h-[26px]")}
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <input
        value={text}
        maxLength={100}
        aria-label={t("player.danmaku.input")}
        placeholder={t("player.danmaku.placeholder")}
        className={cn("min-w-0 flex-1 bg-transparent px-3 text-white outline-none placeholder:text-white/55", big ? "text-sm" : "text-xs")}
        onChange={(e) => setText(e.currentTarget.value)}
        onFocus={() => onTyping(true)}
        onBlur={() => onTyping(false)}
        onKeyDown={(e) => {
          // 输入框里按 Esc 只退出输入，不退出网页全屏
          if (e.key === "Escape") {
            e.stopPropagation();
            e.currentTarget.blur();
          }
        }}
      />
      <button type="submit" disabled={!text.trim() || busy} className={cn("h-full shrink-0 bg-accent px-3 font-medium text-accent-fg disabled:opacity-50", big ? "text-sm" : "text-xs")}>
        {t("player.danmaku.send")}
      </button>
    </form>
  );
}

export function PlayerControls(p: PlayerControlsProps) {
  const { t } = useTranslation();
  const s = useVideoState(p.video, p.mediaKey);
  const [scrub, setScrub] = useState<number | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  const v = () => p.video.current;
  const ratio = scrub ?? (s.duration ? s.time / s.duration : 0);

  const seek = useScrub(
    useCallback(
      (r: number, done: boolean) => {
        const el = p.video.current;
        if (!el || !Number.isFinite(el.duration)) return;
        if (done) {
          el.currentTime = r * el.duration;
          setScrub(null);
        } else setScrub(r);
      },
      [p.video],
    ),
  );
  const setVolume = useScrub(
    useCallback(
      (r: number) => {
        const el = p.video.current;
        if (!el) return;
        el.volume = r;
        el.muted = r === 0;
      },
      [p.video],
    ),
    true,
  );
  const toggle = () => {
    const el = v();
    if (!el) return;
    togglePlayback(el);
  };
  const vol = s.muted ? 0 : s.volume;
  const VolIcon = vol === 0 ? VolumeX : vol < 0.5 ? Volume1 : Volume2;
  const big = p.webFull || p.fullscreen;
  const btn = big ? BTN_BIG : BTN;
  const textBtn = big ? TEXT_BTN_BIG : TEXT_BTN;
  const subLabel = p.subtitles.find((o) => o.value === p.subtitle)?.label;
  const [typing, setTyping] = useState(false);
  const danmakuOn = useDanmakuPrefs((d) => d.enabled);
  const shown = p.visible || typing;

  return (
    <div className={cn("pointer-events-none absolute inset-0 select-none", !shown && "cursor-none")}>
      {/* 顶部标题 */}
      {!p.compact && (
        <div className={cn("absolute inset-x-0 top-0 transition-opacity duration-200", shown ? "opacity-100" : "opacity-0")}>
          <div className="absolute inset-x-0 top-0 h-[120px] bg-[linear-gradient(rgb(0_0_0/0.45),rgb(0_0_0/0))]" />
          <p className={cn("relative mt-[18px] ml-[19px] truncate pr-6 text-base leading-6 font-medium text-white")}>{p.title}</p>
        </div>
      )}

      {/* 底部控制栏 */}
      <div className={cn("absolute inset-x-0 bottom-0 transition-opacity duration-200", shown ? "pointer-events-auto opacity-100" : "opacity-0")}>
        {/* 遮罩加深加高：字幕、时间和按钮在亮画面上也能看清 */}
        <div className={cn("pointer-events-none absolute inset-x-0 bottom-0 bg-[linear-gradient(rgb(0_0_0/0),rgb(0_0_0/0.4)_50%,rgb(0_0_0/0.78))]", big ? "h-[180px]" : "h-[140px]")} />
        {/* 进度条：10px 高的命中区，轨道 4px，悬停加粗到 6px */}
        <div className={cn("relative pt-px", p.compact ? "px-2" : "px-3")}>
          <div
            role="slider"
            aria-label={t("player.seek")}
            aria-valuemin={0}
            aria-valuemax={Math.round(s.duration)}
            aria-valuenow={Math.round(ratio * s.duration)}
            aria-valuetext={`${fmt(ratio * s.duration)} / ${fmt(s.duration)}`}
            tabIndex={-1}
            className="group/progress relative flex h-2.5 cursor-pointer items-start"
            onPointerDown={seek}
            onPointerMove={(e) => {
              const r = e.currentTarget.getBoundingClientRect();
              setHover(Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)));
            }}
            onPointerLeave={() => setHover(null)}
          >
            <div className="relative h-1 w-full rounded-[1.5px] bg-white/20 transition-[height] duration-100 group-hover/progress:h-1.5">
              <div className="absolute inset-y-0 left-0 bg-white/30" style={{ width: `${s.duration ? Math.min(1, s.buffered / s.duration) * 100 : 0}%` }} />
              <div className="absolute inset-y-0 left-0 bg-accent" style={{ width: `${ratio * 100}%` }} />
              {/* 片头片尾的起止处留一道缝 */}
              {s.duration > 0 &&
                p.marks?.flatMap(([a, b]) => [a, b]).map((x, i) =>
                  x > 0 && x < s.duration ? <div key={i} className="absolute inset-y-0 w-0.5 -translate-x-1/2 bg-black/55" style={{ left: `${(x / s.duration) * 100}%` }} /> : null,
                )}
              <div
                className="absolute top-1/2 size-3 -translate-x-1/2 -translate-y-1/2 rounded-full bg-white opacity-0 shadow transition-opacity group-hover/progress:opacity-100"
                style={{ left: `${ratio * 100}%`, opacity: scrub != null ? 1 : undefined }}
              />
            </div>
            {hover != null && s.duration > 0 && (
              <span className="absolute bottom-4 -translate-x-1/2 rounded-sm bg-[rgb(21_21_21/0.9)] px-1.5 py-0.5 text-xs text-white tabular-nums" style={{ left: `${hover * 100}%` }}>
                {fmt(hover * s.duration)}
              </span>
            )}
          </div>
        </div>
        {/* 按钮行：标准尺寸进度条下 9px、按钮 22px 高、底部 13px；放大时 15px / 32px / 41px。弹幕输入框居中，播放区太窄时在按钮上方单独一行 */}
        <div className={cn(big ? "mt-[15px] mb-[41px]" : "mt-[9px] mb-[13px]", p.compact ? "px-1" : "px-3")}>
          <CenteredBar
            className={big ? "h-8" : "h-[22px]"}
            min={180}
            max={420}
            stack={big ? 44 : 35}
            onStack={p.onDanmakuRow}
            left={
              <>
                {!p.compact && p.onPrev && (
                  <button aria-label={t("player.prevEpisode")} title={t("player.prevEpisode")} className={btn} onClick={p.onPrev}>
                    <SkipBack className="fill-current" />
                  </button>
                )}
                <button aria-label={s.playing ? t("player.pause") : t("player.play")} title={s.playing ? t("player.pause") : t("player.play")} className={btn} onClick={toggle}>
                  {s.playing ? <Pause className="fill-current" /> : <Play className="fill-current" />}
                </button>
                {!p.compact && p.onNext && (
                  <NextButton status={p.nextStatus} className={btn} onClick={p.onNext} />
                )}
                <span className={cn("mr-1.5 ml-0.5 whitespace-nowrap text-white/80 tabular-nums", big ? "text-sm" : "text-xs")}>
                  {/* 当前时间按总时长的位数占宽，走秒时右侧控件不跟着挪 */}
                  <span className="inline-block text-right" style={{ minWidth: `${fmt(s.duration).length}ch` }}>
                    {fmt(ratio * s.duration, s.duration >= 3600)}
                  </span>
                  <span className="px-0.5"> / </span>
                  {fmt(s.duration)}
                </span>
              </>
            }
            right={
              !p.compact && (
                <>
                  {p.onChangeSource && <button className={textBtn} onClick={p.onChangeSource}>{t("online.changeSource")}</button>}
                  {p.danmaku && (
                    <HoverMenu
                      className={cn(big && "h-8")}
                      panelClassName="text-left"
                      trigger={
                        <button className={cn(textBtn, !danmakuOn && "text-white/45 line-through decoration-1")} title={t("player.danmaku.settings")}>
                          {t("player.danmaku.title")}
                        </button>
                      }
                    >
                      <DanmakuSettings dark compact />
                    </HoverMenu>
                  )}
                  {big && p.episodes.length > 0 && (
                    <HoverMenu className="h-8" gapClassName="pb-[31px]" panelClassName="bg-transparent py-0" trigger={<button className={cn(textBtn, "w-[54px]")}>{t("player.episodes")}</button>}>
                      <EpisodeMenu slots={p.episodes} currentId={p.currentId} onPlay={p.onPlayEpisode} />
                    </HoverMenu>
                  )}
                  {p.subtitles.length > 1 && (
                    <HoverMenu
                      className={cn("mr-2.5", big && "h-8")}
                      trigger={
                        <button className={cn(textBtn, "max-w-28")} title={subLabel}>
                          <span className="truncate">{p.subtitle === p.subtitles[0]?.value ? t("player.subtitles") : t("player.subtitlesOn")}</span>
                        </button>
                      }
                    >
                      {p.subtitles.map((o) => (
                        <button key={o.value} className={cn("block h-9 w-full max-w-60 truncate px-4 hover:bg-white/10", o.value === p.subtitle && "text-accent")} onClick={() => p.onSubtitle(o.value)}>
                          {o.label}
                        </button>
                      ))}
                    </HoverMenu>
                  )}
                  <HoverMenu className={cn(big && "h-8")} trigger={<button className={cn(textBtn, big ? "w-[66px]" : "w-[50px]")}>{s.rate === 1 ? t("player.speed") : `${s.rate}x`}</button>}>
                    {RATES.map((r) => (
                      <button key={r} className={cn("block h-9 w-full px-4 hover:bg-white/10", r === s.rate && "text-accent")} onClick={() => setPlaybackRate(v(), r)}>
                        {r === 1 ? "1.0x" : `${r}x`}
                      </button>
                    ))}
                  </HoverMenu>
                  {/* 音量：点击静音，悬停弹出竖向滑条 */}
                  <div className={cn("group/menu relative flex items-center", big ? "h-8" : "h-[22px]")}>
                    <button aria-label={vol === 0 ? t("player.unmute") : t("player.mute")} title={vol === 0 ? t("player.unmute") : t("player.mute")} className={btn} onClick={() => v() && (v()!.muted = !v()!.muted)}>
                      <VolIcon />
                    </button>
                    <div className="invisible absolute bottom-full left-1/2 z-20 -translate-x-1/2 pb-3 opacity-0 transition-opacity duration-200 group-hover/menu:visible group-hover/menu:opacity-100">
                      <div className="flex w-8 flex-col items-center rounded-sm bg-[rgb(21_21_21/0.9)] pt-2 pb-3 text-xs text-white/90">
                        <span className="mb-2 tabular-nums">{Math.round(vol * 100)}</span>
                        <div role="slider" aria-label={t("player.volume")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(vol * 100)} className="relative flex h-[68px] w-4 cursor-pointer justify-center" onPointerDown={setVolume}>
                          <div className="relative h-full w-[3px] rounded-full bg-white/25">
                            <div className="absolute inset-x-0 bottom-0 rounded-full bg-accent" style={{ height: `${vol * 100}%` }} />
                            <div className="absolute left-1/2 size-3 -translate-x-1/2 translate-y-1/2 rounded-full bg-accent" style={{ bottom: `${vol * 100}%` }} />
                          </div>
                        </div>
                      </div>
                    </div>
                  </div>
                  {p.theater != null && !big && (
                    <button aria-label={t(p.theater ? "player.exitTheater" : "player.theater")} title={t(p.theater ? "player.exitTheater" : "player.theater")} className={cn(btn, p.theater && "text-accent hover:text-accent")} onClick={p.onTheater}>
                      <RectangleHorizontal />
                    </button>
                  )}
                  {!p.fullscreen && (
                    <button aria-label={t(p.webFull ? "player.exitWebFullscreen" : "player.webFullscreen")} title={t(p.webFull ? "player.exitWebFullscreen" : "player.webFullscreen")} className={btn} onClick={p.onWebFull}>
                      {p.webFull ? <Shrink /> : <Expand />}
                    </button>
                  )}
                  {p.onFullscreen && (
                    <button aria-label={t(p.fullscreen ? "player.exitFullscreen" : "player.fullscreen")} title={t(p.fullscreen ? "player.exitFullscreen" : "player.fullscreen")} className={btn} onClick={p.onFullscreen}>
                      {p.fullscreen ? <Minimize /> : <Maximize />}
                    </button>
                  )}
                </>
              )
            }
          >
            {!p.compact && p.onSendDanmaku && <DanmakuInput big={big} onSend={p.onSendDanmaku} onTyping={setTyping} />}
          </CenteredBar>
        </div>
      </div>
    </div>
  );
}
