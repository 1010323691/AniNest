/**
 * 弹幕时钟：每一帧估计当前播放时间。
 *
 * 各端都读同一个 `<video>` 接口（Android 独立版由 android-media.ts 把原生播放器的快照映射到这个元素上，
 * 播放中约 300 ms 才更新一次 currentTime），所以在两次更新之间按经过的真实时间 × 倍速插值。
 * 暂停、拖动中、缓冲等待时停住；在线缓冲时 stream-sync 会真的暂停视频，这里看真实的 `paused`。
 */

/** 插值最多领先最近一次更新这么多秒（更新断了不至于越跑越远） */
export const MAX_LEAD = 1;
/** 新读数与估计相差小于此值时平滑并入，否则直接跳到新读数（拖动、换源） */
export const SNAP = 0.5;

export interface MediaLike {
  currentTime: number;
  paused: boolean;
  seeking: boolean;
  playbackRate: number;
  addEventListener(type: string, listener: () => void): void;
  removeEventListener(type: string, listener: () => void): void;
}

export interface DanmakuClock {
  /** 当前估计的播放时间（秒） */
  now(): number;
  /** 时间是否在走（停住时不必重画） */
  running(): boolean;
  dispose(): void;
}

const EVENTS = ["timeupdate", "seeking", "seeked", "play", "pause", "ratechange", "waiting", "playing", "canplay", "loadedmetadata", "ended"] as const;

export function createClock(media: MediaLike, wall: () => number = () => performance.now()): DanmakuClock {
  let base = media.currentTime;
  let at = wall();
  let stalled = false;
  const currentRate = () => (Number.isFinite(media.playbackRate) && media.playbackRate > 0 ? media.playbackRate : 1);
  // 改倍速前走过的那段按旧倍速算
  let rate = currentRate();
  const frozen = () => media.paused || media.seeking || stalled;
  const estimate = () => {
    if (frozen()) return base;
    return base + Math.min(MAX_LEAD, ((wall() - at) / 1000) * rate);
  };
  const onEvent = (type: (typeof EVENTS)[number]) => () => {
    if (type === "ratechange") {
      // Android 的 currentTime 是上一次快照：改倍速时接着估计值走，不退回快照
      base = estimate();
      at = wall();
      rate = currentRate();
      return;
    }
    if (type === "waiting") stalled = true;
    else if (type === "playing" || type === "canplay" || type === "seeked") stalled = false;
    const actual = media.currentTime;
    if (type === "timeupdate" && !frozen()) {
      // 读数在估计附近：取两者中点，避免 300 ms 一次的快照让弹幕抖动
      const guess = estimate();
      base = Math.abs(actual - guess) < SNAP ? guess + (actual - guess) / 2 : actual;
    } else {
      base = actual;
    }
    at = wall();
  };
  const listeners = EVENTS.map((type) => [type, onEvent(type)] as const);
  for (const [type, fn] of listeners) media.addEventListener(type, fn);
  return {
    now: estimate,
    running: () => !frozen(),
    dispose: () => {
      for (const [type, fn] of listeners) media.removeEventListener(type, fn);
    },
  };
}
