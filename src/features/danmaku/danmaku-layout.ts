/**
 * 弹幕排布（ADR 0011）。纯函数：整集弹幕一次排好轨道，某一时刻的画面只取决于播放时间，
 * 所以拖动、倍速、暂停都不需要特殊处理。后端给 mpv 生成 ASS 时使用同样的参数。
 */

export type DanmakuMode = 1 | 4 | 5;

export interface DanmakuComment {
  /** 出现时间（秒） */
  time: number;
  /** 1 滚动、4 底部、5 顶部 */
  mode: DanmakuMode;
  /** 0xRRGGBB */
  color: number;
  text: string;
  /** 来源：dandan 弹弹play开放弹幕网络、aninest 平台用户、local 本机发送（旧数据缺省按本机） */
  source?: "dandan" | "aninest" | "local";
  /** 本次播放里自己刚发的：加框标出 */
  own?: boolean;
}

/** 滚动弹幕从右边进入到完全离开左边的时长（秒），长短弹幕时长相同、速度不同 */
export const SCROLL_SECONDS = 8;
/** 顶部、底部弹幕停留时长（秒） */
export const FIXED_SECONDS = 4;
/** 行高 = 字号 × 此值 */
export const LINE_HEIGHT = 1.25;
/** 同一轨道前后两条之间至少空出的距离（字号的倍数） */
export const GAP = 1;

export interface LayoutOptions {
  /** 画布尺寸（CSS 像素） */
  width: number;
  height: number;
  fontSize: number;
  /** 显示区域：从顶部算起占画面高度的比例（0–1] */
  area: number;
  /** 文字宽度（CSS 像素） */
  measure: (text: string) => number;
}

export interface Placed {
  comment: DanmakuComment;
  kind: "scroll" | "top" | "bottom";
  /** 第几条轨道（滚动、顶部从上往下数，底部从显示区域底边往上数） */
  row: number;
  /** 文字顶边距画布顶边（CSS 像素） */
  y: number;
  width: number;
  /** 开始显示 / 结束显示（秒） */
  start: number;
  end: number;
}

export interface Layout {
  /** 按开始时间排序 */
  items: Placed[];
  width: number;
  lineHeight: number;
}

/** 显示区域里放得下几条轨道（至少一条） */
export function trackCount(height: number, area: number, fontSize: number): number {
  const usable = height * Math.min(1, Math.max(0, area));
  return Math.max(1, Math.floor(usable / (fontSize * LINE_HEIGHT)));
}

/** 滚动弹幕的速度（像素 / 秒）：SCROLL_SECONDS 内走完「画布宽 + 文字宽」 */
export function speedOf(width: number, textWidth: number): number {
  return (width + textWidth) / SCROLL_SECONDS;
}

/**
 * 贪心排轨：每条弹幕放进第一条不会与前一条相撞的轨道，都放不下就丢掉（弹幕太密时自动抽稀）。
 * 滚动弹幕不相撞的两个条件：新弹幕出现时前一条的尾巴已离开右边并空出间距；前一条离开画面前新弹幕追不上它。
 */
export function layoutDanmaku(comments: readonly DanmakuComment[], o: LayoutOptions): Layout {
  const rows = trackCount(o.height, o.area, o.fontSize);
  const lineHeight = o.fontSize * LINE_HEIGHT;
  const gap = o.fontSize * GAP;
  const areaBottom = Math.min(o.height, rows * lineHeight);
  const sorted = [...comments].sort((a, b) => a.time - b.time || (a.text < b.text ? -1 : a.text > b.text ? 1 : 0));
  // 每条轨道上最近一条：滚动轨道记开始时间、宽度、速度；顶部 / 底部记结束时间
  const scroll: ({ start: number; width: number; speed: number } | null)[] = new Array(rows).fill(null);
  const top: number[] = new Array(rows).fill(-Infinity);
  const bottom: number[] = new Array(rows).fill(-Infinity);
  const items: Placed[] = [];
  for (const c of sorted) {
    if (!Number.isFinite(c.time) || c.time < 0 || !c.text) continue;
    const width = o.measure(c.text);
    if (c.mode === 5 || c.mode === 4) {
      const lanes = c.mode === 5 ? top : bottom;
      let row = lanes.findIndex((end) => end <= c.time);
      // 自己刚发的不抽稀：放进最早空出来的轨道（可能与别的重叠）
      if (row < 0 && c.own) row = lanes.indexOf(Math.min(...lanes));
      if (row < 0) continue;
      lanes[row] = c.time + FIXED_SECONDS;
      const y = c.mode === 5 ? row * lineHeight : areaBottom - (row + 1) * lineHeight;
      items.push({ comment: c, kind: c.mode === 5 ? "top" : "bottom", row, y, width, start: c.time, end: c.time + FIXED_SECONDS });
      continue;
    }
    const speed = speedOf(o.width, width);
    let row = scroll.findIndex((prev) => {
      if (!prev) return true;
      const dt = c.time - prev.start;
      // 前一条的尾巴已进入画面并空出间距
      if (prev.speed * dt < prev.width + gap) return false;
      // 前一条完全离开时，新弹幕的头还没追到左边缘
      const remaining = prev.start + SCROLL_SECONDS - c.time;
      return remaining <= 0 || speed * remaining <= o.width;
    });
    if (row < 0 && c.own) row = scroll.reduce((best, prev, i) => (prev!.start < scroll[best]!.start ? i : best), 0);
    if (row < 0) continue;
    scroll[row] = { start: c.time, width, speed };
    items.push({ comment: c, kind: "scroll", row, y: row * lineHeight, width, start: c.time, end: c.time + SCROLL_SECONDS });
  }
  return { items, width: o.width, lineHeight };
}

export interface Frame {
  item: Placed;
  /** 文字左边距画布左边（CSS 像素） */
  x: number;
}

/** 第一条开始时间不早于 t 的下标 */
function lowerBound(items: readonly Placed[], t: number): number {
  let lo = 0;
  let hi = items.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (items[mid]!.start < t) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/** 在 [from, to] 这段时间里会出现在画面上的弹幕 */
export function itemsBetween(layout: Layout, from: number, to: number): Placed[] {
  const longest = Math.max(SCROLL_SECONDS, FIXED_SECONDS);
  return layout.items.slice(lowerBound(layout.items, from - longest), lowerBound(layout.items, to + 1e-9)).filter((item) => item.end > from);
}

/** t 时刻在画面上的弹幕及其横坐标 */
export function frameAt(layout: Layout, t: number): Frame[] {
  return itemsBetween(layout, t, t).map((item) => ({
    item,
    x: item.kind === "scroll" ? layout.width - speedOf(layout.width, item.width) * (t - item.start) : (layout.width - item.width) / 2,
  }));
}

/** 字号：随播放区高度缩放，手机竖屏也不小于 14px */
export const SIZE_RATIO = { small: 0.032, normal: 0.038, large: 0.046 } as const;
export type DanmakuSize = keyof typeof SIZE_RATIO;
export function fontSizeFor(height: number, size: DanmakuSize): number {
  return Math.round(Math.min(36, Math.max(14, height * SIZE_RATIO[size])));
}
