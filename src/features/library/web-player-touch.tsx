import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode, type RefObject, type PointerEvent as ReactPointerEvent } from "react";
import { Check, ChevronLeft, Ellipsis, Link2, Lock, LockOpen, Maximize, Minimize, Pause, PictureInPicture2, Play, SkipBack, SkipForward, Sun, Volume2, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Sheet, SheetItem } from "@/components/ui/sheet";
import { cn } from "@/lib/utils";
import type { MediaFile } from "@/types/library";
import type { SubtitleOption } from "./web-player-controls";
import { EpisodePanel, type EpisodeSlot } from "./web-player-parts";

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
      setPaused(v.paused);
      // 开始播放（含自动播放）后按 3 秒无操作隐藏
      if (!v.paused) arm();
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
    rate: number;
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
    if (v.paused || v.ended) void v.play().catch(() => {});
    else v.pause();
  };

  const onDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!e.isPrimary) return;
    const rect = e.currentTarget.getBoundingClientRect();
    // 左边缘留给系统返回手势
    if (e.clientX - rect.left < EDGE) return;
    const v = video.current;
    const state = {
      id: e.pointerId,
      x: e.clientX,
      y: e.clientY,
      w: rect.width,
      h: rect.height,
      left: rect.left,
      mode: "none" as const,
      startTime: v?.currentTime ?? 0,
      startValue: 0,
      rate: v?.playbackRate ?? 1,
      holdTimer: undefined as ReturnType<typeof setTimeout> | undefined,
    };
    g.current = state;
    if (locked) return;
    state.holdTimer = setTimeout(() => {
      const cur = g.current;
      const el = video.current;
      if (!cur || cur.mode !== "none" || !el || el.paused) return;
      cur.mode = "hold";
      cur.rate = el.playbackRate;
      el.playbackRate = 2;
      setSpeeding(true);
      navigator.vibrate?.(10);
    }, LONG_PRESS);
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const onMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const cur = g.current;
    if (!cur || cur.id !== e.pointerId || locked) return;
    const dx = e.clientX - cur.x;
    const dy = e.clientY - cur.y;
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
        const ry = (cur.y - (e.currentTarget.getBoundingClientRect().top ?? 0)) / cur.h;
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
      if (v && speeding) v.playbackRate = cur.rate;
      setSpeeding(false);
      return;
    }
    if (cur.mode === "seek") {
      const fb = feedback;
      if (v && fb?.kind === "seek") v.currentTime = fb.target;
      flash(fb, 300);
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
        className="absolute inset-y-0 right-0 flex w-[min(340px,80%)] flex-col bg-[rgb(16_19_26/0.94)] pr-[env(safe-area-inset-right)] text-white shadow-pop"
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

interface TouchControlsProps {
  video: RefObject<HTMLVideoElement | null>;
  mediaKey: unknown;
  visible: boolean;
  title: string;
  /** 横屏或全屏：菜单改为播放区内的右侧面板，显示锁屏与选集 */
  expanded: boolean;
  locked: boolean;
  onLock: (locked: boolean) => void;
  onActivity: () => void;
  onClose: () => void;
  onPrev?: () => void;
  onNext?: () => void;
  subtitles: SubtitleOption[];
  subtitle: string;
  onSubtitle: (v: string) => void;
  fullscreen: boolean;
  onFullscreen: () => void;
  episodes: EpisodeSlot[];
  currentId: number;
  onPlayEpisode: (f: MediaFile) => void;
  marks?: [number, number][];
  /** 「···」更多 */
  onCopyLink: (() => void) | null;
  linkCopied: boolean;
  onPip: (() => void) | null;
  watched: boolean;
  onToggleWatched: () => void;
}

/** 视频的播放状态（换集时 video 元素会换掉，用 mediaKey 重新订阅） */
function useVideoState(video: RefObject<HTMLVideoElement | null>, mediaKey: unknown) {
  const [s, setS] = useState({ playing: false, time: 0, duration: 0, buffered: 0, rate: 1 });
  useEffect(() => {
    const v = video.current;
    if (!v) return;
    const read = () => {
      let buffered = 0;
      for (let i = 0; i < v.buffered.length; i++) if (v.buffered.start(i) <= v.currentTime + 0.5) buffered = Math.max(buffered, v.buffered.end(i));
      setS({ playing: !v.paused && !v.ended, time: v.currentTime, duration: Number.isFinite(v.duration) ? v.duration : 0, buffered, rate: v.playbackRate });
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
export function TouchControls(p: TouchControlsProps) {
  const { t } = useTranslation();
  const s = useVideoState(p.video, p.mediaKey);
  const [scrub, setScrub] = useState<number | null>(null);
  const [panel, setPanel] = useState<"subtitle" | "speed" | "episodes" | "more" | null>(null);
  const ratio = scrub ?? (s.duration ? s.time / s.duration : 0);
  const show = p.visible && !panel;

  const toggle = () => {
    const el = p.video.current;
    if (!el) return;
    if (el.paused || el.ended) void el.play().catch(() => {});
    else el.pause();
    p.onActivity();
  };

  const seek = useCallback(
    (e: ReactPointerEvent<HTMLElement>) => {
      const el = e.currentTarget;
      const rect = el.getBoundingClientRect();
      const at = (ev: { clientX: number }) => clamp((ev.clientX - rect.left) / rect.width, 0, 1);
      el.setPointerCapture(e.pointerId);
      setScrub(at(e));
      const move = (ev: PointerEvent) => {
        setScrub(at(ev));
        p.onActivity();
      };
      const up = (ev: PointerEvent) => {
        const v = p.video.current;
        if (v && Number.isFinite(v.duration)) v.currentTime = at(ev) * v.duration;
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
    const v = p.video.current;
    if (v) v.playbackRate = r;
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

  return (
    <div className="pointer-events-none absolute inset-0 z-[2] select-none">
      {/* 隐藏时底边 2px 进度 */}
      <div className={cn("absolute inset-x-0 bottom-0 h-0.5 bg-white/20 transition-opacity duration-200", show ? "opacity-0" : "opacity-100")}>
        <div className="h-full bg-accent" style={{ width: `${ratio * 100}%` }} />
      </div>

      {/* 锁定：只显示解锁按钮（横屏左侧中间） */}
      {p.expanded && (p.locked || show) && (
        <button
          aria-label={t(p.locked ? "player.unlock" : "player.lock")}
          className={cn(ICON_BTN, "absolute top-1/2 left-[max(1rem,env(safe-area-inset-left))] -translate-y-1/2 bg-black/45")}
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
          <div className={cn("absolute inset-x-0 top-0 flex items-center gap-1 bg-[linear-gradient(rgb(0_0_0/0.55),rgb(0_0_0/0))] pt-1 pb-6", p.expanded ? "px-[max(0.5rem,env(safe-area-inset-left))]" : "px-1")}>
            <button aria-label={t("player.close")} className={ICON_BTN} onClick={p.onClose}>
              <ChevronLeft className="!size-7" />
            </button>
            <p className="min-w-0 flex-1 truncate text-[15px] font-medium text-white">{p.title}</p>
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
              <Ellipsis />
            </button>
          </div>

          {/* 中间：上一集 · 播放 · 下一集 */}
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
              <button aria-label={t("player.nextEpisode")} className={ICON_BTN} onClick={p.onNext}>
                <SkipForward className="fill-current" />
              </button>
            ) : (
              <span className="size-11" />
            )}
          </div>

          {/* 底部：进度条 + 时间 + 按钮 */}
          <div className={cn("absolute inset-x-0 bottom-0 bg-[linear-gradient(rgb(0_0_0/0),rgb(0_0_0/0.7))]", p.expanded ? "pt-8" : "pt-5", p.expanded ? "px-[max(0.75rem,env(safe-area-inset-left))] pb-[max(0.5rem,env(safe-area-inset-bottom))]" : "px-2 pb-0.5")}>
            <div className={cn("flex items-center gap-2", !p.expanded && "gap-1")}>
              <span className="pointer-events-none shrink-0 pl-1 text-xs text-white/90 tabular-nums">{fmt(ratio * s.duration)}</span>
              {/* 进度条：轨道 4px，命中区 32px 高 */}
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
              <span className="pointer-events-none shrink-0 text-xs text-white/90 tabular-nums">{fmt(s.duration)}</span>
              {!p.expanded && (
                <button aria-label={t(p.fullscreen ? "player.exitFullscreen" : "player.fullscreen")} className={ICON_BTN} onClick={p.onFullscreen}>
                  <Maximize className="!size-5" />
                </button>
              )}
            </div>
            {p.expanded && (
              <div className="flex items-center justify-end gap-1">
                {p.episodes.length > 0 && (
                  <button className={TEXT_BTN} onClick={() => setPanel("episodes")}>
                    {t("player.episodes")}
                  </button>
                )}
                {p.subtitles.length > 1 && (
                  <button className={TEXT_BTN} onClick={() => setPanel("subtitle")}>
                    {p.subtitle === p.subtitles[0]?.value ? t("player.subtitles") : t("player.subtitlesOn")}
                  </button>
                )}
                <button className={TEXT_BTN} onClick={() => setPanel("speed")}>
                  {s.rate === 1 ? t("player.speed") : `${s.rate}×`}
                </button>
                <button aria-label={t(p.fullscreen ? "player.exitFullscreen" : "player.fullscreen")} className={ICON_BTN} onClick={p.onFullscreen}>
                  {p.fullscreen ? <Minimize /> : <Maximize />}
                </button>
              </div>
            )}
          </div>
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
          <EpisodePanel
            slots={p.episodes}
            currentId={p.currentId}
            playing={s.playing}
            onPlay={(f) => {
              setPanel(null);
              p.onPlayEpisode(f);
            }}
            className="bg-transparent shadow-none"
          />
        </SidePanel>
      )}
      {p.expanded && panel === "more" && (
        <SidePanel title={t("player.more")} onClose={() => setPanel(null)}>
          <div className="px-4">{moreItems}</div>
        </SidePanel>
      )}

      {/* 竖屏：底部抽屉 */}
      {!p.expanded && (
        <>
          <Sheet open={panel === "subtitle"} onOpenChange={(o) => !o && setPanel(null)} title={subtitleTitle}>
            <OptionList options={p.subtitles} value={p.subtitle} onPick={pickSubtitle} />
          </Sheet>
          <Sheet open={panel === "speed"} onOpenChange={(o) => !o && setPanel(null)} title={speedTitle}>
            <OptionList options={rateOptions} value={s.rate} onPick={pickRate} />
          </Sheet>
          <Sheet open={panel === "more"} onOpenChange={(o) => !o && setPanel(null)} title={p.title}>
            <div className="flex flex-col">{moreItems}</div>
          </Sheet>
        </>
      )}
    </div>
  );
}
