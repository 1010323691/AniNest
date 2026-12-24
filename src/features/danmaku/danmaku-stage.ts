/**
 * 弹幕舞台：每条弹幕只画一次（一张小画布），移动交给浏览器的合成器（Web Animations 的 transform），
 * 主线程忙（解复用、字幕、界面刷新）时也不掉帧。逐帧在一张大画布上重画文字不可行：
 * iPhone 的 WebKit 描边不走缓存，同屏 40 条一帧就要 17 ms 以上。
 *
 * 舞台有自己匀速走的时间，只在与播放时间偏差明显时才校正，避免每次 timeupdate 都把弹幕挪一下。
 */
import type { DanmakuClock } from "./danmaku-clock";
import { SCROLL_SECONDS, itemsBetween, type Layout, type Placed } from "./danmaku-layout";

/** 偏差超过这么多秒：直接按播放时间重排（拖动、换源、长时间卡住后） */
export const SNAP_DRIFT = 0.25;
/** 偏差超过它开始微调速度，回到 NUDGE_STOP 以内为止；弹幕早晚几十毫秒看不出来 */
export const NUDGE_START = 0.06;
export const NUDGE_STOP = 0.015;
/** 微调幅度：快慢 4% 肉眼看不出 */
export const NUDGE = 0.04;

/** 按偏差（播放时间 − 舞台时间，秒）决定舞台速度的倍数；null 表示差太多，要重排 */
export function steer(drift: number, nudging: boolean): number | null {
  const size = Math.abs(drift);
  if (size > SNAP_DRIFT) return null;
  if (size <= (nudging ? NUDGE_STOP : NUDGE_START)) return 1;
  return drift > 0 ? 1 + NUDGE : 1 - NUDGE;
}

/** 提前这么多秒建好将要出现的弹幕，主线程短暂卡住也不会晚出现 */
const LOOKAHEAD = 0.8;
const TICK_MS = 200;

export interface Sprite {
  el: HTMLElement;
  /** 文字左边到元素左边的留白（CSS 像素） */
  inset: number;
}

interface StageOptions {
  layer: HTMLElement;
  layout: Layout;
  clock: DanmakuClock;
  /** 当前倍速 */
  rate: () => number;
  sprite: (item: Placed) => Sprite;
}

export interface Stage {
  /** 对齐一次。`reset`：拖动之后，不论偏差大小都重排 */
  sync(reset?: boolean): void;
  dispose(): void;
}

export function createStage({ layer, layout, clock, rate: mediaRate, sprite }: StageOptions): Stage {
  const live = new Map<Placed, { anim: Animation; retime: (rate: number) => void }>();
  const elements = new Map<Placed, HTMLElement>();
  const timeline = () => Number(document.timeline.currentTime ?? performance.now());
  const dpr = window.devicePixelRatio || 1;
  // 舞台时间 = media + (时间线现在 − at) × rate
  let media = clock.now();
  let at = timeline();
  let rate = mediaRate();
  let running = false;
  let nudging = false;
  let timer = 0;

  const now = () => (running ? media + ((timeline() - at) / 1000) * rate : media);
  const rebase = () => {
    media = now();
    at = timeline();
  };
  /**
   * 让一条弹幕与舞台时间一致。倍速折算进动画时长，不能用 playbackRate：它不等于 1 时
   * WebKit 会把动画退回主线程，而 iPhone 的常速是 1.000001（见 playback-video.tsx）
   */
  const align = (item: Placed) => {
    const { anim, retime } = live.get(item)!;
    retime(rate);
    if (running) {
      anim.startTime = at + ((item.start - media) * 1000) / rate;
    } else {
      anim.pause();
      anim.currentTime = ((media - item.start) * 1000) / rate;
    }
  };
  const alignAll = () => {
    for (const item of live.keys()) align(item);
  };

  const spawn = (item: Placed) => {
    const { el, inset } = sprite(item);
    const y = Math.round(item.y * dpr) / dpr;
    const place = (x: number) => `translate3d(${x - inset}px, ${y}px, 0)`;
    let anim: Animation;
    let lead = 0;
    if (item.kind === "scroll") {
      // 开始前停在右边界外、结束后停在左边界外，都看不见
      const frames = [{ transform: place(layout.width + inset) }, { transform: place(-item.width - inset) }];
      const travel = layout.width + item.width;
      // 两端各多走一段留白，速度与排轨用的一致
      lead = (inset / travel) * SCROLL_SECONDS * 1000;
      anim = el.animate(frames, { fill: "both", easing: "linear" });
    } else {
      el.style.transform = place((layout.width - item.width) / 2);
      el.style.visibility = "hidden";
      anim = el.animate([{ visibility: "visible" }, { visibility: "visible" }], {});
    }
    const duration = (item.end - item.start) * 1000 + 2 * lead;
    let timed = 0;
    const retime = (next: number) => {
      if (next === timed) return;
      timed = next;
      anim.effect?.updateTiming({ delay: -lead / next, duration: duration / next });
    };
    layer.append(el);
    live.set(item, { anim, retime });
    elements.set(item, el);
    align(item);
  };
  const drop = (item: Placed) => {
    live.get(item)?.anim.cancel();
    const el = elements.get(item);
    el?.remove();
    // iOS 对画布总内存有上限，不等垃圾回收就先释放
    if (el instanceof HTMLCanvasElement) el.width = el.height = 0;
    live.delete(item);
    elements.delete(item);
  };

  /** 去掉走完的，建好正在显示和马上要出现的 */
  const fill = () => {
    const t = now();
    for (const item of live.keys()) if (item.end <= t) drop(item);
    for (const item of itemsBetween(layout, t, t + LOOKAHEAD * rate)) if (!live.has(item)) spawn(item);
  };
  const rebuild = (t: number) => {
    for (const item of [...live.keys()]) drop(item);
    media = t;
    at = timeline();
    rate = mediaRate();
    nudging = false;
    fill();
  };

  const sync = (reset = false) => {
    const want = clock.now();
    const run = clock.running() && !document.hidden;
    if (run !== running) {
      rebase();
      running = run;
      alignAll();
    }
    if (run && !timer) timer = window.setInterval(sync, TICK_MS);
    if (!run && timer) {
      window.clearInterval(timer);
      timer = 0;
    }
    const drift = want - now();
    const factor = steer(drift, nudging);
    if (reset || factor === null) return rebuild(want);
    const next = run ? mediaRate() * factor : rate;
    if (next !== rate) {
      rebase();
      rate = next;
      nudging = factor !== 1;
      alignAll();
    }
    fill();
  };

  return {
    sync: (reset) => sync(reset === true),
    dispose() {
      window.clearInterval(timer);
      for (const item of [...live.keys()]) drop(item);
    },
  };
}
