import { playbackPaused, togglePlayback } from "../online/stream-sync";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode, type RefObject, type PointerEvent as ReactPointerEvent } from "react";
import { createPortal } from "react-dom";
import { ArrowDownWideNarrow, ArrowUpNarrowWide, Captions, Check, MessageSquareText, ChevronLeft, ChevronRight, Ellipsis, EllipsisVertical, Info, Link2, Lock, LockOpen, Maximize, Pause, PictureInPicture2, Play, SkipBack, SkipForward, Sun, Volume2, X } from "lucide-react";
import { isAndroid } from "@/services/runtime";
import { useTranslation } from "react-i18next";
import { Sheet, SheetItem } from "@/components/ui/sheet";
import { displayedRate, setPlaybackRate } from "./playback-video";
import { cn } from "@/lib/utils";
import type { PlayerItem } from "./player-catalog";
import { NextButton, type NextStatus, type SubtitleOption } from "./web-player-controls";
import { CenteredBar } from "./centered-bar";
import { freshIds, type EpisodeSlot } from "./web-player-parts";
import { EpisodeCard, EpisodeCardGrid, EpisodeStrip, episodeRanges } from "@/components/mobile/episode-card";
import { FollowButton } from "@/components/anime/follow-button";
import { Switch } from "@/components/ui/switch";
import { useSettings, useUpdateSettings } from "@/hooks/useSettings";
import type { AnimeDetail } from "@/types/anime";
import { fileName } from "./episodes";
import { DanmakuSettings } from "../danmaku/danmaku-settings";
import { DanmakuIcon, DanmakuToggle } from "../danmaku/danmaku-composer";

/**
 * 触屏播放器（手机与平板）：手势层 + 点击打开的控制层，替代 PC 依赖悬停和键盘的控制栏。
 * - 单击显示 / 隐藏控制层，播放中 3 秒无操作自动隐藏
 * - 双击中间暂停 / 播放；双击左 / 右三分之一快退 / 快进 10 秒，连续点击累加
 * - 左右滑动拖进度；左半屏上下滑调亮度（画面滤镜），右半屏上下滑调音量（iOS 不允许网页改音量，改为提示）
 * - 长按 2 倍速，松手恢复；距左边缘 20px 内不响应，留给系统返回手势
 */

const HIDE_AFTER = 3000;
const RATES = [2, 1.5, 1.25, 1, 0.75, 0.5];
const DOUBLE_TAP = 280;
const LONG_PRESS = 500;
const EDGE = 20;
const SLOP = 12;
const STEP = 10;
/** 横向滑过整个播放区宽度对应的秒数 */
const SWIPE_RANGE = 180;
const BRIGHTNESS_KEY = "aninest.playerBrightness";

function fmt(t: number): string {
  if (!Number.isFinite(t) || t < 0) t = 0;
  const s = Math.floor(t % 60);
  const m = Math.floor(t / 60) % 60;
  const h = Math.floor(t / 3600);
  const mm = String(m).padStart(2, "0");
  const ss = String(s).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/**
 * 强制横屏时播放器整体顺时针转了 90°（见 web-player 的 ROTATED_STYLE），触摸给的是屏幕坐标：
 * 换成播放器自己的坐标系，手势和进度条才按「横过来」的方向工作。没旋转时原样返回。
 */
function rotated(el: Element): boolean {
  return !!el.closest("[data-rotated]");
}
function localPoint(el: Element, x: number, y: number): { x: number; y: number } {
  return rotated(el) ? { x: y, y: window.innerWidth - x } : { x, y };
}
function localRect(el: Element): { left: number; top: number; width: number; height: number } {
  const r = el.getBoundingClientRect();
  return rotated(el) ? { left: r.top, top: window.innerWidth - r.right, width: r.height, height: r.width } : { left: r.left, top: r.top, width: r.width, height: r.height };
}

/** iOS 上 video.volume 只读（始终为 1）：检测一次，决定右侧上下滑是调音量还是提示用音量键 */
let volumeWritable: boolean | null = null;
function canSetVolume(): boolean {
  if (volumeWritable == null) {
    try {
      const probe = document.createElement("video");
      probe.volume = 0.5;
      volumeWritable = Math.abs(probe.volume - 0.5) < 0.01;
    } catch {
      volumeWritable = false;
    }
  }
  return volumeWritable;
}

/** 画面亮度：本机记住，范围 0.3–1.5 */
export function useBrightness(): [number, (v: number) => void] {
  const [value, setValue] = useState(() => {
    try {
      const v = Number(localStorage.getItem(BRIGHTNESS_KEY));
      return v >= 0.3 && v <= 1.5 ? v : 1;
    } catch {
      return 1;
    }
  });
  const set = useCallback((v: number) => {
    setValue(v);
    try {
      localStorage.setItem(BRIGHTNESS_KEY, String(v));
    } catch {
      /* 只影响下次打开 */
    }
  }, []);
  return [value, set];
}

/** 触屏控制层的显隐：单击切换，播放中 3 秒无操作自动隐藏；暂停时一直显示 */
export function useTouchControls(video: RefObject<HTMLVideoElement | null>, mediaKey: unknown) {
  const [visible, setVisible] = useState(true);
  const [paused, setPaused] = useState(true);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const arm = useCallback(() => {
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setVisible(false), HIDE_AFTER);
  }, []);
  useEffect(() => {
    const v = video.current;
    if (!v) return;
    const on = () => {
      setPaused(playbackPaused(v));
      // 开始播放（含自动播放）后按 3 秒无操作隐藏
      if (!playbackPaused(v)) arm();
    };
    v.addEventListener("play", on);
    v.addEventListener("pause", on);
    on();
    return () => {
      v.removeEventListener("play", on);
      v.removeEventListener("pause", on);
    };
  }, [video, mediaKey, arm]);
  useEffect(() => () => clearTimeout(timer.current), []);
  const show = useCallback(() => {
    setVisible(true);
    arm();
  }, [arm]);
  const toggle = useCallback(() => {
    setVisible((v) => {
      if (!v) arm();
      else clearTimeout(timer.current);
      return !v;
    });
  }, [arm]);
  return { visible: visible || paused, show, toggle, hide: () => setVisible(false) };
}

type Feedback =
  | { kind: "seek"; target: number; delta: number; duration: number }
  | { kind: "level"; which: "brightness" | "volume"; value: number; max: number }
  | { kind: "tap"; side: "back" | "forward"; seconds: number }
  | { kind: "hint"; text: string }
  | null;

interface GestureLayerProps {
  video: RefObject<HTMLVideoElement | null>;
  locked: boolean;
  brightness: number;
  onBrightness: (v: number) => void;
  /** 单击：切换控制层（锁定时只显示解锁按钮） */
  onTap: () => void;
  /** 有手势操作时保持控制层可见 */
  onActivity: () => void;
}

/** 手势层：盖在视频和字幕上，控制层按钮在它之上，不会误触 */
export function GestureLayer({ video, locked, brightness, onBrightness, onTap, onActivity }: GestureLayerProps) {
  const { t } = useTranslation();
  const [feedback, setFeedback] = useState<Feedback>(null);
  const [speeding, setSpeeding] = useState(false);
  const g = useRef<{
    id: number;
    x: number;
    y: number;
    w: number;
    h: number;
    left: number;
    mode: "none" | "seek" | "brightness" | "volume" | "hold";
    startTime: number;
    startValue: number;
    speed?: { video: HTMLVideoElement; rate: number };
    holdTimer?: ReturnType<typeof setTimeout>;
  } | null>(null);
  const lastTap = useRef<{ at: number; x: number; zone: "back" | "mid" | "forward" } | null>(null);
  const tapTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const seekCombo = useRef<{ side: "back" | "forward"; seconds: number; until: number } | null>(null);
  const fbTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  const flash = useCallback((fb: Feedback, ms = 700) => {
    setFeedback(fb);
    clearTimeout(fbTimer.current);
    fbTimer.current = setTimeout(() => setFeedback(null), ms);
  }, []);
  useEffect(
    () => () => {
      clearTimeout(fbTimer.current);
      clearTimeout(tapTimer.current);
      clearTimeout(g.current?.holdTimer);
      const speed = g.current?.speed;
      if (speed && speed.video.isConnected) setPlaybackRate(speed.video, speed.rate);
    },
    [],
  );

  const zoneOf = (x: number, left: number, w: number) => {
    const r = (x - left) / w;
    return r < 1 / 3 ? "back" : r > 2 / 3 ? "forward" : "mid";
  };

  const jump = (side: "back" | "forward") => {
    const v = video.current;
    if (!v) return;
    const combo = seekCombo.current && seekCombo.current.side === side && Date.now() < seekCombo.current.until ? seekCombo.current.seconds + STEP : STEP;
    seekCombo.current = { side, seconds: combo, until: Date.now() + 700 };
    const max = Number.isFinite(v.duration) ? v.duration : Infinity;
    v.currentTime = clamp(v.currentTime + (side === "forward" ? STEP : -STEP), 0, max);
    flash({ kind: "tap", side, seconds: combo });
    onActivity();
  };

  const togglePlay = () => {
    const v = video.current;
    if (!v) return;
    togglePlayback(v);
  };

  const onDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!e.isPrimary) return;
    const rect = localRect(e.currentTarget);
    const pt = localPoint(e.currentTarget, e.clientX, e.clientY);
    // 左边缘留给系统返回手势
    if (e.clientX - e.currentTarget.getBoundingClientRect().left < EDGE) return;
    const v = video.current;
    const state = {
      id: e.pointerId,
      x: pt.x,
      y: pt.y,
      w: rect.width,
      h: rect.height,
      left: rect.left,
      mode: "none" as const,
      startTime: v?.currentTime ?? 0,
      startValue: 0,
      holdTimer: undefined as ReturnType<typeof setTimeout> | undefined,
    };
    g.current = state;
    if (locked) return;
    state.holdTimer = setTimeout(() => {
      const cur = g.current;
      const el = video.current;
      if (!cur || cur !== state || cur.mode !== "none" || !el || el.paused) return;
      cur.mode = "hold";
      if (el.playbackRate !== 2) {
        cur.speed = { video: el, rate: el.playbackRate };
        setPlaybackRate(el, 2);
      }
      setSpeeding(true);
      navigator.vibrate?.(10);
    }, LONG_PRESS);
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const onMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const cur = g.current;
    if (!cur || cur.id !== e.pointerId || locked) return;
    const pt = localPoint(e.currentTarget, e.clientX, e.clientY);
    const dx = pt.x - cur.x;
    const dy = pt.y - cur.y;
    const v = video.current;
    if (!v) return;
    if (cur.mode === "none") {
      if (Math.abs(dx) < SLOP && Math.abs(dy) < SLOP) return;
      clearTimeout(cur.holdTimer);
      if (Math.abs(dx) > Math.abs(dy)) {
        if (!Number.isFinite(v.duration) || !v.duration) return;
        cur.mode = "seek";
      } else {
        // 上下 10% 留给系统下拉菜单与底部手势
        const ry = (cur.y - localRect(e.currentTarget).top) / cur.h;
        if (ry < 0.1 || ry > 0.9) return;
        const right = cur.x - cur.left > cur.w / 2;
        if (right) {
          if (!canSetVolume()) {
            flash({ kind: "hint", text: t("player.volumeKeyHint") }, 1600);
            cur.mode = "hold";
            return;
          }
          cur.mode = "volume";
          cur.startValue = v.muted ? 0 : v.volume;
        } else {
          // A CSS filter cannot dim the native video layer.
          if (isAndroid) { cur.mode = "hold"; return; }
          cur.mode = "brightness";
          cur.startValue = brightness;
        }
      }
    }
    onActivity();
    if (cur.mode === "seek") {
      const delta = (dx / cur.w) * SWIPE_RANGE;
      const target = clamp(cur.startTime + delta, 0, v.duration);
      setFeedback({ kind: "seek", target, delta: target - cur.startTime, duration: v.duration });
    } else if (cur.mode === "volume") {
      const value = clamp(cur.startValue - dy / (cur.h * 0.8), 0, 1);
      v.muted = value === 0;
      v.volume = value;
      setFeedback({ kind: "level", which: "volume", value, max: 1 });
    } else if (cur.mode === "brightness") {
      const value = clamp(cur.startValue - (dy / (cur.h * 0.8)) * 1.2, 0.3, 1.5);
      onBrightness(value);
      setFeedback({ kind: "level", which: "brightness", value: value - 0.3, max: 1.2 });
    }
  };

  const onUp = (e: ReactPointerEvent<HTMLDivElement>) => {
    const cur = g.current;
    if (!cur || cur.id !== e.pointerId) return;
    clearTimeout(cur.holdTimer);
    g.current = null;
    const v = video.current;
    if (cur.mode === "hold") {
      if (cur.speed && cur.speed.video === v) setPlaybackRate(v, cur.speed.rate);
      setSpeeding(false);
      return;
    }
    if (cur.mode === "seek") {
      const fb = feedback;
      if (e.type !== "pointercancel") {
        if (v && fb?.kind === "seek") v.currentTime = fb.target;
        flash(fb, 300);
      } else {
        flash(null, 0);
      }
      return;
    }
    if (cur.mode === "brightness" || cur.mode === "volume") {
      flash(feedback, 500);
      return;
    }
    if (e.type === "pointercancel") return;
    // 轻点：先看是否在连续快进 / 快退中，再判断单击还是双击
    if (locked) return onTap();
    const zone = zoneOf(cur.x, cur.left, cur.w);
    const now = Date.now();
    if (zone !== "mid" && seekCombo.current && seekCombo.current.side === zone && now < seekCombo.current.until) {
      clearTimeout(tapTimer.current);
      lastTap.current = null;
      jump(zone);
      return;
    }
    const prev = lastTap.current;
    if (prev && now - prev.at < DOUBLE_TAP && Math.abs(prev.x - cur.x) < 60) {
      clearTimeout(tapTimer.current);
      lastTap.current = null;
      if (zone === "mid") togglePlay();
      else jump(zone);
      return;
    }
    lastTap.current = { at: now, x: cur.x, zone };
    clearTimeout(tapTimer.current);
    tapTimer.current = setTimeout(() => {
      lastTap.current = null;
      onTap();
    }, DOUBLE_TAP);
  };

  return (
    <div
      className="absolute inset-0 z-[1] touch-none select-none"
      onPointerDown={onDown}
      onPointerMove={onMove}
      onPointerUp={onUp}
      onPointerCancel={onUp}
      onContextMenu={(e) => e.preventDefault()}
    >
      {speeding && (
        <div role="status" className="pointer-events-none absolute top-4 left-1/2 flex -translate-x-1/2 items-center gap-1.5 rounded-full bg-black/65 px-3.5 py-1.5 text-sm font-semibold text-white">
          <SkipForward className="size-4 fill-current" />
          {t("player.speedHold")}
        </div>
      )}
      {feedback?.kind === "seek" && (
        <div role="status" className="pointer-events-none absolute top-1/2 left-1/2 -translate-x-1/2 -translate-y-1/2 rounded-xl bg-black/65 px-4 py-2.5 text-center text-white tabular-nums">
          <p className="text-xl font-bold">
            {fmt(feedback.target)}
            <span className="text-sm font-medium text-white/70"> / {fmt(feedback.duration)}</span>
          </p>
          <p className="text-sm text-white/80">
            {feedback.delta >= 0 ? "+" : "−"}
            {fmt(Math.abs(feedback.delta))}
          </p>
        </div>
      )}
      {feedback?.kind === "level" && (
        <div role="status" className={cn("pointer-events-none absolute top-1/2 flex -translate-y-1/2 flex-col items-center gap-2 rounded-full bg-black/60 px-2 py-3 text-white", feedback.which === "brightness" ? "left-6" : "right-6")}>
          {feedback.which === "brightness" ? <Sun className="size-4" aria-label={t("player.brightness")} /> : <Volume2 className="size-4" aria-label={t("player.volume")} />}
          <div className="relative h-24 w-1 overflow-hidden rounded-full bg-white/25">
            <div className="absolute inset-x-0 bottom-0 rounded-full bg-white" style={{ height: `${(feedback.value / feedback.max) * 100}%` }} />
          </div>
          <span className="text-xs tabular-nums">{Math.round((feedback.value / feedback.max) * 100)}</span>
        </div>
      )}
      {feedback?.kind === "tap" && (
        <div role="status" className={cn("pointer-events-none absolute top-1/2 -translate-y-1/2 rounded-full bg-black/55 px-4 py-2 text-sm font-semibold text-white", feedback.side === "back" ? "left-[12%]" : "right-[12%]")}>
          {feedback.side === "back" ? `−${feedback.seconds}s` : `+${feedback.seconds}s`}
        </div>
      )}
      {feedback?.kind === "hint" && (
        <div role="status" className="pointer-events-none absolute top-1/2 left-1/2 w-max max-w-[80%] -translate-x-1/2 -translate-y-1/2 rounded-lg bg-black/70 px-3.5 py-2 text-center text-sm text-white">
          {feedback.text}
        </div>
      )}
    </div>
  );
}

/** 横屏 / 全屏时的右侧面板：渲染在播放区里面（元素全屏时只有播放区可见） */
function SidePanel({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const { t } = useTranslation();
  return (
    <div className="dark pointer-events-auto absolute inset-0 z-20" onClick={onClose}>
      <div
        role="dialog"
        aria-label={title}
        className="absolute inset-y-0 right-0 flex w-[min(340px,80%)] flex-col bg-[rgb(16_19_26/0.94)] pr-[var(--sa-r,env(safe-area-inset-right))] text-white shadow-pop"
        onClick={(e) => e.stopPropagation()}
      >
        <header className="flex h-12 shrink-0 items-center justify-between pl-4">
          <h3 className="text-[15px] font-semibold">{title}</h3>
          <button aria-label={t("common.close")} className="flex size-11 items-center justify-center text-white/80" onClick={onClose}>
            <X className="size-5" />
          </button>
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto pb-3">{children}</div>
      </div>
    </div>
  );
}

function OptionList<T extends string | number>({ options, value, onPick, dark }: { options: { value: T; label: string }[]; value: T; onPick: (v: T) => void; dark?: boolean }) {
  return (
    <div className={cn("flex flex-col", dark && "px-2")}>
      {options.map((o) => {
        const on = o.value === value;
        return (
          <button
            key={String(o.value)}
            className={cn(
              "flex min-h-[52px] items-center justify-between gap-3 text-left text-base",
              dark ? "rounded-lg px-3 active:bg-white/10" : "border-b border-border last:border-b-0 active:bg-surface-3",
              on && "font-semibold text-accent",
            )}
            onClick={() => onPick(o.value)}
          >
            <span className="min-w-0 truncate">{o.label}</span>
            {on && <Check className="size-5 shrink-0" />}
          </button>
        );
      })}
    </div>
  );
}

/** 触屏播放器的选项面板：竖屏渲染在视频下方区域，横屏 / 全屏渲染在播放区右侧 */
export type TouchPanel = "subtitle" | "speed" | "episodes" | "more" | "danmaku";

interface TouchControlsProps {
  /** 当前打开的面板（由播放页持有，视频下方的信息区也能打开） */
  panel: TouchPanel | null;
  onPanel: (panel: TouchPanel | null) => void;
  /** 竖屏：面板渲染进这个容器（视频下方区域）；没有时退回底部抽屉 */
  portal?: HTMLElement | null;
  video: RefObject<HTMLVideoElement | null>;
  mediaKey: unknown;
  visible: boolean;
  title: string;
  /** 横屏或全屏：菜单改为播放区内的右侧面板，显示锁屏与选集 */
  expanded: boolean;
  rotatedPhone: boolean;
  locked: boolean;
  onLock: (locked: boolean) => void;
  onActivity: () => void;
  onClose: () => void;
  onPrev?: () => void;
  onNext?: () => void;
  nextStatus?: NextStatus;
  subtitles: SubtitleOption[];
  subtitle: string;
  onSubtitle: (v: string) => void;
  fullscreen: boolean;
  onFullscreen: () => void;
  episodes: EpisodeSlot[];
  currentId: number | string;
  onChangeSource?: () => void;
  onPlayEpisode: (f: PlayerItem) => void;
  marks?: [number, number][];
  /** 「···」更多 */
  onCopyLink: (() => void) | null;
  linkCopied: boolean;
  onPip: (() => void) | null;
  watched: boolean;
  onToggleWatched: () => void;
  /** 有番剧信息时提供弹幕设置 */
  danmaku: boolean;
  /** 打开发弹幕输入条 */
  onComposeDanmaku?: () => void;
}

/** 视频的播放状态（换集时 video 元素会换掉，用 mediaKey 重新订阅） */
export function useVideoState(video: RefObject<HTMLVideoElement | null>, mediaKey: unknown) {
  const [s, setS] = useState({ playing: false, time: 0, duration: 0, buffered: 0, rate: 1 });
  useEffect(() => {
    const v = video.current;
    if (!v) return;
    const read = () => {
      let buffered = 0;
      for (let i = 0; i < v.buffered.length; i++) if (v.buffered.start(i) <= v.currentTime + 0.5) buffered = Math.max(buffered, v.buffered.end(i));
      setS({ playing: !playbackPaused(v) && !v.ended, time: v.currentTime, duration: Number.isFinite(v.duration) ? v.duration : 0, buffered, rate: displayedRate(v) });
    };
    const events = ["play", "pause", "ended", "timeupdate", "durationchange", "loadedmetadata", "progress", "ratechange", "seeking"];
    events.forEach((e) => v.addEventListener(e, read));
    read();
    return () => events.forEach((e) => v.removeEventListener(e, read));
  }, [video, mediaKey]);
  return s;
}

const ICON_BTN = "pointer-events-auto flex size-11 shrink-0 items-center justify-center rounded-full text-white active:bg-white/15 [&_svg]:size-6";
const TEXT_BTN = "pointer-events-auto flex h-11 shrink-0 items-center justify-center rounded-full px-2.5 text-[15px] font-semibold text-white active:bg-white/15";

/** 触屏控制层：顶部关闭 / 标题 / 更多，中间上一集 / 播放 / 下一集，底部进度条与字幕、倍速、全屏 */
/** 平板网页未全屏时，发弹幕入口在进度条下占的高度（h-9 加下边距 6px） */
export const COMPOSE_ROW = 42;

export function TouchControls(p: TouchControlsProps) {
  const { t } = useTranslation();
  const s = useVideoState(p.video, p.mediaKey);
  const [scrub, setScrub] = useState<number | null>(null);
  const panel = p.panel;
  const setPanel = p.onPanel;
  const ratio = scrub ?? (s.duration ? s.time / s.duration : 0);
  // 竖屏面板只盖视频下方，控制层照常显示；横屏面板盖在播放区上，打开时收起控制层
  const show = p.visible && !(panel && (p.expanded || !p.portal));

  const toggle = () => {
    const el = p.video.current;
    if (!el) return;
    togglePlayback(el);
    p.onActivity();
  };

  const seek = useCallback(
    (e: ReactPointerEvent<HTMLElement>) => {
      const el = e.currentTarget;
      const rect = localRect(el);
      const at = (ev: { clientX: number; clientY: number }) => clamp((localPoint(el, ev.clientX, ev.clientY).x - rect.left) / rect.width, 0, 1);
      el.setPointerCapture(e.pointerId);
      setScrub(at(e));
      const move = (ev: PointerEvent) => {
        setScrub(at(ev));
        p.onActivity();
      };
      const up = (ev: PointerEvent) => {
        const v = p.video.current;
        if (ev.type !== "pointercancel" && v && Number.isFinite(v.duration)) v.currentTime = at(ev) * v.duration;
        setScrub(null);
        el.removeEventListener("pointermove", move);
        el.removeEventListener("pointerup", up);
        el.removeEventListener("pointercancel", up);
      };
      el.addEventListener("pointermove", move);
      el.addEventListener("pointerup", up);
      el.addEventListener("pointercancel", up);
    },
    [p],
  );

  const rateOptions = useMemo(() => RATES.map((r) => ({ value: r, label: r === 1 ? "1.0×" : `${r}×` })), []);
  const pickRate = (r: number) => {
    setPlaybackRate(p.video.current, r);
    setPanel(null);
  };
  const pickSubtitle = (v: string) => {
    p.onSubtitle(v);
    setPanel(null);
  };

  const moreItems = (
    <>
      {p.onCopyLink && (
        <SheetItem
          onSelect={() => {
            p.onCopyLink?.();
            setPanel(null);
          }}
          hint={p.linkCopied ? t("player.linkCopied") : undefined}
        >
          <Link2 />
          <span className="flex min-w-0 flex-col">
            {t("player.copyLink")}
            <span className="text-xs text-fg-muted">{t("player.copyLinkHint")}</span>
          </span>
        </SheetItem>
      )}
      {p.onPip && (
        <SheetItem
          onSelect={() => {
            p.onPip?.();
            setPanel(null);
          }}
        >
          <PictureInPicture2 />
          <span className="flex min-w-0 flex-col">
            {t("player.pip")}
            <span className="text-xs text-fg-muted">{t("player.pipAssHint")}</span>
          </span>
        </SheetItem>
      )}
      {p.danmaku && (
        <SheetItem onSelect={() => setPanel("danmaku")}>
          <MessageSquareText />
          {t("player.danmaku.settings")}
        </SheetItem>
      )}
      <SheetItem
        onSelect={() => {
          p.onToggleWatched();
          setPanel(null);
        }}
      >
        <Check />
        {t(p.watched ? "player.markedWatched" : "player.markWatched")}
      </SheetItem>
    </>
  );

  const subtitleTitle = t("player.subtitleTitle");
  const speedTitle = t("player.speedTitle");
  /** 进度条：轨道 4px，命中区 32px 高 */
  const slider = (
    <div
      role="slider"
      aria-label={t("player.seek")}
      aria-valuemin={0}
      aria-valuemax={Math.round(s.duration)}
      aria-valuenow={Math.round(ratio * s.duration)}
      aria-valuetext={`${fmt(ratio * s.duration)} / ${fmt(s.duration)}`}
      tabIndex={0}
      className="pointer-events-auto relative flex h-8 min-w-0 flex-1 touch-none items-center"
      onPointerDown={seek}
    >
      <div className="relative h-1 w-full rounded-full bg-white/25">
        <div className="absolute inset-y-0 left-0 rounded-full bg-white/35" style={{ width: `${s.duration ? Math.min(1, s.buffered / s.duration) * 100 : 0}%` }} />
        <div className="absolute inset-y-0 left-0 rounded-full bg-accent" style={{ width: `${ratio * 100}%` }} />
        {s.duration > 0 &&
          p.marks?.flatMap(([a, b]) => [a, b]).map((x, i) =>
            x > 0 && x < s.duration ? <div key={i} className="absolute inset-y-0 w-0.5 -translate-x-1/2 bg-black/55" style={{ left: `${(x / s.duration) * 100}%` }} /> : null,
          )}
        <div className={cn("absolute top-1/2 -translate-x-1/2 -translate-y-1/2 rounded-full bg-white shadow", scrub != null ? "size-4" : "size-3")} style={{ left: `${ratio * 100}%` }} />
      </div>
      {scrub != null && s.duration > 0 && (
        <span className="absolute bottom-8 -translate-x-1/2 rounded bg-black/75 px-1.5 py-0.5 text-xs text-white tabular-nums" style={{ left: `${scrub * 100}%` }}>
          {fmt(scrub * s.duration)}
        </span>
      )}
    </div>
  );

  /** 发弹幕入口：点开输入条 */
  const composeButton = p.onComposeDanmaku && (
    <button
      className={cn(
        "pointer-events-auto flex min-w-0 flex-1 items-center rounded-full bg-white/85 px-4 text-left text-neutral-500 active:bg-white/70",
        p.expanded ? "h-10 text-[15px]" : "h-9 text-sm",
      )}
      onClick={p.onComposeDanmaku}
    >
      <span className="truncate">{t("player.danmaku.placeholder")}</span>
    </button>
  );

  return (
    <div className="pointer-events-none absolute inset-0 z-[2] select-none">
      {/* 锁定：只显示解锁按钮（横屏右侧中间，左边缘留给系统返回手势） */}
      {p.expanded && (p.locked || show) && (
        <button
          aria-label={t(p.locked ? "player.unlock" : "player.lock")}
          className={cn(ICON_BTN, "absolute top-1/2 right-[max(1rem,var(--sa-r,env(safe-area-inset-right)))] -translate-y-1/2 bg-black/35")}
          onClick={() => {
            p.onLock(!p.locked);
            p.onActivity();
          }}
        >
          {p.locked ? <Lock /> : <LockOpen />}
        </button>
      )}

      {!p.locked && (
        <div className={cn("absolute inset-0 transition-opacity duration-200", show ? "opacity-100" : "invisible opacity-0")}>
          {/* 顶部：关闭 · 标题 · 更多 */}
          <div
            className={cn(
              "absolute inset-x-0 top-0 flex items-center gap-1 bg-[linear-gradient(rgb(0_0_0/0.55),rgb(0_0_0/0))]",
              p.expanded
                ? "pt-[max(0.5rem,var(--sa-t,env(safe-area-inset-top)))] pr-[max(0.75rem,var(--sa-r,env(safe-area-inset-right)))] pb-10 pl-[max(0.5rem,var(--sa-l,env(safe-area-inset-left)))]"
                : "px-1 pt-1 pb-6",
              p.rotatedPhone && "pl-[max(0.75rem,var(--sa-l))]",
            )}
          >
            {/* 全屏时返回先退出全屏，和 App 播放器一致；横着拿手机但没进全屏时直接关闭播放页 */}
            <button aria-label={t(p.expanded && p.fullscreen ? "player.exitFullscreen" : "player.close")} className={ICON_BTN} onClick={p.expanded && p.fullscreen ? p.onFullscreen : p.onClose}>
              <ChevronLeft className="!size-7" />
            </button>
            <p className={cn("min-w-0 flex-1 truncate font-medium text-white", p.expanded ? "text-[17px] font-semibold" : "text-[15px]")}>{p.title}</p>
            {p.onChangeSource && <button className={TEXT_BTN} onClick={p.onChangeSource}>{t("online.changeSource")}</button>}
            {p.expanded && p.onPip && (
              <button aria-label={t("player.pip")} className={ICON_BTN} onClick={p.onPip}>
                <PictureInPicture2 />
              </button>
            )}
            {/* 竖屏播放区矮：字幕、倍速放在顶栏，底部只留进度一行 */}
            {!p.expanded && p.subtitles.length > 1 && (
              <button className={cn(TEXT_BTN, "text-sm")} onClick={() => setPanel("subtitle")}>
                {p.subtitle === p.subtitles[0]?.value ? t("player.subtitles") : t("player.subtitlesOn")}
              </button>
            )}
            {!p.expanded && (
              <button className={cn(TEXT_BTN, "text-sm")} onClick={() => setPanel("speed")}>
                {s.rate === 1 ? t("player.speed") : `${s.rate}×`}
              </button>
            )}
            <button aria-label={t("player.more")} className={ICON_BTN} onClick={() => setPanel("more")}>
              {p.expanded ? <EllipsisVertical /> : <Ellipsis />}
            </button>
          </div>

          {/* 中间：上一集 · 播放 · 下一集（竖屏；横屏把播放、下一集放到左下角，画面中间不挡） */}
          {!p.expanded && (
          <div className="absolute inset-x-0 top-1/2 flex -translate-y-1/2 items-center justify-center gap-8">
            {p.onPrev ? (
              <button aria-label={t("player.prevEpisode")} className={ICON_BTN} onClick={p.onPrev}>
                <SkipBack className="fill-current" />
              </button>
            ) : (
              <span className="size-11" />
            )}
            <button aria-label={s.playing ? t("player.pause") : t("player.play")} className={cn(ICON_BTN, "size-14 bg-black/40 [&_svg]:size-7")} onClick={toggle}>
              {s.playing ? <Pause className="fill-current" /> : <Play className="fill-current" />}
            </button>
            {p.onNext ? (
              <NextButton status={p.nextStatus} className={ICON_BTN} onClick={p.onNext} />
            ) : (
              <span className="size-11" />
            )}
          </div>
          )}

          {p.expanded ? (
            // 横屏 / 全屏：左上时间，整宽进度条，下一行左边播放、下一集，右边字幕、选集、倍速
            <div className="absolute inset-x-0 bottom-0 bg-[linear-gradient(rgb(0_0_0/0),rgb(0_0_0/0.7))] pt-10 pr-[max(1rem,var(--sa-r,env(safe-area-inset-right)))] pb-[max(0.25rem,var(--sa-b,env(safe-area-inset-bottom)))] pl-[max(1rem,var(--sa-l,env(safe-area-inset-left)))]">
              <span className="pointer-events-none block pl-0.5 text-[13px] text-white/95 tabular-nums">
                {fmt(ratio * s.duration)}/{fmt(s.duration)}
              </span>
              {slider}
              <div className="-mx-2">
                <CenteredBar
                  min={120}
                  max={560}
                  left={
                    <>
                      <button aria-label={s.playing ? t("player.pause") : t("player.play")} className={ICON_BTN} onClick={toggle}>
                        {s.playing ? <Pause className="fill-current" /> : <Play className="fill-current" />}
                      </button>
                      {p.onNext && (
                        <NextButton status={p.nextStatus} className={ICON_BTN} onClick={p.onNext} />
                      )}
                      {/* 弹幕：开关、设置、发送（照 B 站横屏底栏） */}
                      {p.danmaku && (
                        <>
                          <DanmakuToggle className={ICON_BTN} />
                          <button aria-label={t("player.danmaku.settings")} className={ICON_BTN} onClick={() => setPanel("danmaku")}>
                            <DanmakuIcon badge="settings" />
                          </button>
                        </>
                      )}
                    </>
                  }
                  right={
                    <div className="flex items-center gap-2">
                      {p.subtitles.length > 1 && (
                        <button className={TEXT_BTN} onClick={() => setPanel("subtitle")}>
                          {p.subtitle === p.subtitles[0]?.value ? t("player.subtitles") : t("player.subtitlesOn")}
                        </button>
                      )}
                      {p.episodes.length > 0 && (
                        <button className={TEXT_BTN} onClick={() => setPanel("episodes")}>
                          {t("player.episodes")}
                        </button>
                      )}
                      <button className={TEXT_BTN} onClick={() => setPanel("speed")}>
                        {s.rate === 1 ? t("player.speed") : `${s.rate}×`}
                      </button>
                      {/* 横着拿手机但还没全屏（如 Android 地址栏还在）：保留进入全屏的入口；全屏后由左上返回退出 */}
                      {!p.fullscreen && (
                        <button aria-label={t("player.fullscreen")} className={ICON_BTN} onClick={p.onFullscreen}>
                          <Maximize className="!size-5" />
                        </button>
                      )}
                    </div>
                  }
                >
                  {composeButton}
                </CenteredBar>
              </div>
            </div>
          ) : (
            // 竖屏：一行进度，两端时间，右侧全屏
            <div className="absolute inset-x-0 bottom-0 bg-[linear-gradient(rgb(0_0_0/0),rgb(0_0_0/0.7))] px-2 pt-5 pb-0.5">
              <div className="flex items-center gap-1">
                <span className="pointer-events-none shrink-0 pl-1 text-xs text-white/90 tabular-nums">{fmt(ratio * s.duration)}</span>
                {slider}
                <span className="pointer-events-none shrink-0 text-xs text-white/90 tabular-nums">{fmt(s.duration)}</span>
                <button aria-label={t(p.fullscreen ? "player.exitFullscreen" : "player.fullscreen")} className={ICON_BTN} onClick={p.onFullscreen}>
                  <Maximize className="!size-5" />
                </button>
              </div>
              {/* 平板网页未全屏：进度条下面居中一条；手机竖屏的在视频下方 */}
              {composeButton && !p.portal && <div className="mx-auto flex max-w-[420px] pb-1.5">{composeButton}</div>}
            </div>
          )}
        </div>
      )}

      {/* 横屏 / 全屏：播放区内的右侧面板 */}
      {p.expanded && panel === "subtitle" && (
        <SidePanel title={subtitleTitle} onClose={() => setPanel(null)}>
          <OptionList dark options={p.subtitles} value={p.subtitle} onPick={pickSubtitle} />
        </SidePanel>
      )}
      {p.expanded && panel === "speed" && (
        <SidePanel title={speedTitle} onClose={() => setPanel(null)}>
          <OptionList dark options={rateOptions} value={s.rate} onPick={pickRate} />
        </SidePanel>
      )}
      {p.expanded && panel === "episodes" && (
        <SidePanel title={t("player.episodes")} onClose={() => setPanel(null)}>
          <div className="px-3">
            <EpisodesBody
              slots={p.episodes}
              currentId={p.currentId}
              progress={s.duration ? s.time / s.duration : 0}
              onPlay={(f) => {
                setPanel(null);
                p.onPlayEpisode(f);
              }}
            />
          </div>
        </SidePanel>
      )}
      {p.expanded && panel === "danmaku" && (
        <SidePanel title={t("player.danmaku.settings")} onClose={() => setPanel(null)}>
          <div className="px-4">
            <DanmakuSettings dark toggle={false} />
          </div>
        </SidePanel>
      )}
      {p.expanded && panel === "more" && (
        <SidePanel title={t("player.more")} onClose={() => setPanel(null)}>
          <div className="px-4">{moreItems}</div>
        </SidePanel>
      )}

      {/* 竖屏：面板渲染在视频下方区域，视频不被遮住 */}
      {!p.expanded &&
        p.portal &&
        panel &&
        createPortal(
          <LowerPanel
            title={panel === "subtitle" ? subtitleTitle : panel === "speed" ? speedTitle : panel === "episodes" ? t("player.episodes") : panel === "danmaku" ? t("player.danmaku.settings") : p.title}
            onClose={() => setPanel(null)}
          >
            {panel === "danmaku" && <DanmakuSettings toggle={false} />}
            {panel === "subtitle" && <OptionList options={p.subtitles} value={p.subtitle} onPick={pickSubtitle} />}
            {panel === "speed" && <OptionList options={rateOptions} value={s.rate} onPick={pickRate} />}
            {panel === "more" && <div className="flex flex-col">{moreItems}</div>}
            {panel === "episodes" && (
              <EpisodesBody
                slots={p.episodes}
                currentId={p.currentId}
                progress={s.duration ? s.time / s.duration : 0}
                onPlay={(f) => {
                  setPanel(null);
                  p.onPlayEpisode(f);
                }}
              />
            )}
          </LowerPanel>,
          p.portal,
        )}
      {/* 没有视频下方区域时（平板竖屏等）：底部抽屉 */}
      {!p.expanded && !p.portal && (
        <>
          <Sheet open={panel === "subtitle"} onOpenChange={(o) => !o && setPanel(null)} title={subtitleTitle}>
            <OptionList options={p.subtitles} value={p.subtitle} onPick={pickSubtitle} />
          </Sheet>
          <Sheet open={panel === "speed"} onOpenChange={(o) => !o && setPanel(null)} title={speedTitle}>
            <OptionList options={rateOptions} value={s.rate} onPick={pickRate} />
          </Sheet>
          <Sheet open={panel === "danmaku"} onOpenChange={(o) => !o && setPanel(null)} title={t("player.danmaku.settings")}>
            <DanmakuSettings />
          </Sheet>
          <Sheet open={panel === "more"} onOpenChange={(o) => !o && setPanel(null)} title={p.title}>
            <div className="flex flex-col">{moreItems}</div>
          </Sheet>
          <Sheet open={panel === "episodes"} onOpenChange={(o) => !o && setPanel(null)} title={t("player.episodes")}>
            <EpisodesBody
              slots={p.episodes}
              currentId={p.currentId}
              progress={s.duration ? s.time / s.duration : 0}
              onPlay={(f) => {
                setPanel(null);
                p.onPlayEpisode(f);
              }}
            />
          </Sheet>
        </>
      )}
    </div>
  );
}

/** 竖屏：盖住视频下方区域的面板（顶部圆角 + 拖拽条），视频保持可见可操作 */
function LowerPanel({ title, onClose, children }: { title: ReactNode; onClose: () => void; children: ReactNode }) {
  const { t } = useTranslation();
  return (
    <div role="dialog" aria-label={typeof title === "string" ? title : undefined} className="absolute inset-0 z-30 flex animate-sheet-up flex-col rounded-t-xl bg-surface-2 shadow-pop">
      <div aria-hidden className="mx-auto mt-1.5 h-1 w-9 shrink-0 rounded-full bg-border-strong" />
      <div className="flex shrink-0 items-center justify-between gap-2 py-1 pr-2 pl-4">
        <h3 className="min-w-0 truncate text-[17px] font-semibold">{title}</h3>
        <button aria-label={t("common.close")} className="flex size-11 shrink-0 items-center justify-center rounded-full text-fg-muted active:bg-surface-3" onClick={onClose}>
          <X className="size-5" />
        </button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 pb-[max(1rem,env(safe-area-inset-bottom))]">{children}</div>
    </div>
  );
}

/** 一格选集的状态：有文件 = 已下载（新入库的标「新」），没有文件 = 未下载、置灰、不能在这里播放 */
export function SlotCard({ slot, fresh, current, progress, onPlay, className }: { slot: EpisodeSlot; fresh: boolean; current: boolean; progress?: number; onPlay: (f: PlayerItem) => void; className?: string }) {
  const f = slot.file;
  return (
    <EpisodeCard
      n={slot.key.startsWith("sp:") ? slot.label : slot.ep ?? slot.label}
      title={slot.name || undefined}
      badge={f && "episodeRef" in f ? null : f ? (fresh ? "new" : "downloaded") : "missing"}
      watched={!!f?.finished}
      playing={current}
      progress={current ? progress : undefined}
      dim={!f}
      onClick={f ? () => onPlay(f) : undefined}
      className={className}
    />
  );
}

function useEpisodeSummary(slots: EpisodeSlot[], withHint = false) {
  const { t } = useTranslation();
  const online = slots.some(({ file }) => file && "episodeRef" in file);
  if (online) return t("player.totalEps", { n: slots.length });
  const downloaded = slots.filter(({ file }) => file).length;
  const summary = t("player.downloadedOf", { n: downloaded, total: slots.length });
  return withHint ? `${summary} · ${t("player.missingHint")}` : summary;
}

/** 选集面板内容：超过 24 集按 12 集分段，可倒序；两列集卡 */
function EpisodesBody({ slots, currentId, progress, onPlay }: { slots: EpisodeSlot[]; currentId: number | string; progress: number; onPlay: (f: PlayerItem) => void }) {
  const { t } = useTranslation();
  const fresh = useMemo(() => freshIds(slots), [slots]);
  const ranges = episodeRanges(slots.length);
  const currentIndex = slots.findIndex((x) => x.file?.id === currentId);
  const [range, setRange] = useState(() => Math.max(0, ranges.findIndex(([a, b]) => currentIndex >= a && currentIndex < b)));
  const [desc, setDesc] = useState(false);
  const [a, b] = ranges[range] ?? [0, slots.length];
  const shown = slots.slice(a, b);
  if (desc) shown.reverse();
  const episodeSummary = useEpisodeSummary(slots, true);
  return (
    <div className="flex flex-col gap-3">
      <p className="text-[13px] text-fg-muted">{episodeSummary}</p>
      <div className="flex items-center gap-1.5">
        <div className="no-scrollbar flex min-w-0 flex-1 gap-1.5 overflow-x-auto">
          {ranges.map(([x, y], i) => (
            <button
              key={x}
              className={cn("h-8 shrink-0 rounded-md px-3 text-sm tabular-nums", i === range ? "bg-accent-soft font-semibold text-accent" : "text-fg-muted")}
              onClick={() => setRange(i)}
            >
              {slots[x]?.label}-{slots[y - 1]?.label}
            </button>
          ))}
        </div>
        <button className="flex h-8 shrink-0 items-center gap-1 rounded-md px-2 text-[13px] text-fg-muted active:bg-surface-3" onClick={() => setDesc(!desc)}>
          {desc ? <ArrowUpNarrowWide className="size-4" /> : <ArrowDownWideNarrow className="size-4" />}
          {t(desc ? "player.orderAsc" : "player.orderDesc")}
        </button>
      </div>
      <EpisodeCardGrid>
        {shown.map((slot) => (
          <SlotCard key={slot.key} slot={slot} fresh={!!slot.file && fresh.has(slot.file.id)} current={slot.file?.id === currentId} progress={progress} onPlay={onPlay} />
        ))}
      </EpisodeCardGrid>
    </div>
  );
}

/** 手机竖屏信息区的图标操作 */
function InfoAction({ icon, label, on, onClick }: { icon: ReactNode; label: string; on?: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      aria-pressed={on}
      onClick={onClick}
      className={cn("flex min-w-0 flex-1 flex-col items-center gap-1.5 rounded-lg py-1 text-xs active:bg-surface-3 [&_svg]:size-6", on ? "text-accent" : "text-fg-muted")}
    >
      {icon}
      <span className="max-w-full truncate">{label}</span>
    </button>
  );
}

/**
 * 手机竖屏：视频下方的信息区。标题与所属番剧、一排图标操作、横滑选集与自动连播、番剧卡。
 * 选集、字幕等面板由播放页渲染在这块区域之上。
 */
export function MobilePlayerInfo({
  onComposeDanmaku,
  video,
  file,
  current,
  slots,
  detail,
  onPanel,
  onPlay,
  hasSubtitles,
  watched,
  onToggleWatched,
  onPip,
  onCopyLink,
  linkCopied,
  onDetail,
}: {
  video: RefObject<HTMLVideoElement | null>;
  file: PlayerItem;
  current: EpisodeSlot | undefined;
  slots: EpisodeSlot[];
  detail: AnimeDetail | undefined;
  onPanel: (panel: TouchPanel) => void;
  onPlay: (f: PlayerItem) => void;
  hasSubtitles: boolean;
  watched: boolean;
  onToggleWatched: () => void;
  onPip: (() => void) | null;
  onCopyLink: (() => void) | null;
  linkCopied: boolean;
  onDetail: (() => void) | null;
  /** 有番剧信息时：「点我发弹幕」与弹幕开关 */
  onComposeDanmaku?: () => void;
}) {
  const { t } = useTranslation();
  const s = useVideoState(video, file.id);
  const fresh = useMemo(() => freshIds(slots), [slots]);
  const autoPlayNext = useSettings().data?.player.autoPlayNext ?? true;
  const { patch } = useUpdateSettings();
  const title = [file.episode != null ? t("anime.episodeN", { n: current?.label ?? file.episode }) : null, current?.name || (file.episode == null ? fileName(file) : null)].filter(Boolean).join(" · ");
  const animeTitle = detail?.nameCn || detail?.name || file.title;
  const episodeSummary = useEpisodeSummary(slots);
  const watchedCount = slots.filter((x) => x.file?.finished).length;
  const total = detail?.eps || slots.length;
  const meta = [animeTitle, detail?.eps ? t("player.totalEps", { n: detail.eps }) : null, t("player.watchedOf", { n: watchedCount, total })].filter(Boolean).join(" · ");

  return (
    <div className="flex flex-col gap-2.5 p-2.5 pb-[calc(1.5rem+env(safe-area-inset-bottom))]">
      {onComposeDanmaku && (
        // 照 B 站：灰色胶囊「点我发弹幕」，右端是白底的弹幕开关
        <div className="flex h-10 items-center rounded-full border border-border bg-surface-3">
          <button type="button" onClick={onComposeDanmaku} className="flex h-full min-w-0 flex-1 items-center rounded-l-full pl-4 text-left text-[15px] text-fg-muted">
            <span className="truncate">{t("player.danmaku.compose")}</span>
          </button>
          <DanmakuToggle className="-my-px -mr-px flex h-10 w-14 shrink-0 items-center justify-center rounded-full border border-border bg-surface text-fg active:bg-surface-2 [&_svg]:size-[26px]" />
        </div>
      )}
      <section className="flex flex-col gap-3 rounded-[10px] bg-surface p-3.5">
        <div className="min-w-0">
          <h2 className="text-[17px] leading-snug font-bold">{title || file.title}</h2>
          <button type="button" disabled={!onDetail} onClick={onDetail ?? undefined} className="mt-1 flex max-w-full items-center gap-0.5 text-left text-[12.5px] text-fg-muted">
            <span className="truncate">{meta}</span>
            {onDetail && <ChevronRight className="size-3.5 shrink-0" />}
          </button>
        </div>
        <div className="flex">
          <InfoAction icon={<Check />} label={t(watched ? "player.markedWatched" : "player.markWatched")} on={watched} onClick={onToggleWatched} />
          {hasSubtitles && <InfoAction icon={<Captions />} label={t("player.subtitles")} onClick={() => onPanel("subtitle")} />}
          {onPip && <InfoAction icon={<PictureInPicture2 />} label={t("player.pip")} onClick={onPip} />}
          {onCopyLink && <InfoAction icon={<Link2 />} label={t(linkCopied ? "player.linkCopied" : "player.copyLinkShort")} on={linkCopied} onClick={onCopyLink} />}
          {onDetail && <InfoAction icon={<Info />} label={t("player.animeDetail")} onClick={onDetail} />}
        </div>
      </section>

      {slots.length > 0 && (
        <section className="flex flex-col gap-3 rounded-[10px] bg-surface p-3">
          <div className="flex items-center justify-between gap-3">
            <h3 className="shrink-0 text-base font-bold">{t("player.episodes")}</h3>
            <button type="button" onClick={() => onPanel("episodes")} className="-my-2 flex h-10 min-w-0 items-center gap-0.5 text-[12.5px] text-fg-muted">
              <span className="truncate">{episodeSummary}</span>
              <ChevronRight className="size-3.5 shrink-0" />
            </button>
          </div>
          <EpisodeStrip key={file.id}>
            {slots.map((slot) => (
              <SlotCard key={slot.key} slot={slot} fresh={!!slot.file && fresh.has(slot.file.id)} current={slot.file?.id === file.id} progress={s.duration ? s.time / s.duration : 0} onPlay={onPlay} />
            ))}
          </EpisodeStrip>
          <label className="flex items-center gap-2.5 text-[13px] text-fg-muted">
            <Switch checked={autoPlayNext} onCheckedChange={(v) => void patch("player", { autoPlayNext: v })} />
            {t("player.autoPlayNext")}
          </label>
        </section>
      )}

      {detail && (
        <section className="flex items-center gap-3 rounded-[10px] bg-surface p-3">
          <button type="button" disabled={!onDetail} onClick={onDetail ?? undefined} className="flex min-w-0 flex-1 items-center gap-3 text-left">
            <span className="h-[72px] w-[54px] shrink-0 overflow-hidden rounded-md bg-surface-3">{detail.cover && <img src={detail.cover} alt="" className="size-full object-cover" />}</span>
            <span className="flex min-w-0 flex-col gap-1">
              <b className="truncate text-[15px] font-semibold">{animeTitle}</b>
              {detail.summary && <span className="line-clamp-2 text-[12.5px] leading-relaxed text-fg-muted">{detail.summary}</span>}
            </span>
          </button>
          <FollowButton anime={detail} followed={!!detail.subscription} size="sm" variant="outline" className="h-8 shrink-0 rounded-full px-3" />
        </section>
      )}
    </div>
  );
}
