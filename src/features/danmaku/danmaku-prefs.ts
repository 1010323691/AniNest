import { create } from "zustand";
import type { DanmakuSize } from "./danmaku-layout";

/** 弹幕显示设置：只存在本机（各设备屏幕不同），与播放器布局、亮度的记忆方式一致 */
export interface DanmakuPrefs {
  enabled: boolean;
  /** 不透明度 0.2–1 */
  opacity: number;
  /** 显示区域：从顶部算起占画面的比例；默认 3/4，避开底部字幕 */
  area: number;
  size: DanmakuSize;
}

export const AREAS = [0.25, 0.5, 0.75, 1] as const;
export const SIZES: DanmakuSize[] = ["small", "normal", "large"];
export const DEFAULT_PREFS: DanmakuPrefs = { enabled: true, opacity: 0.85, area: 0.75, size: "normal" };

const KEY = "aninest.danmaku";

/** 读本机保存的设置；缺项或值不合法时用默认值 */
export function parsePrefs(raw: string | null): DanmakuPrefs {
  try {
    const v = raw ? (JSON.parse(raw) as Partial<DanmakuPrefs>) : {};
    return {
      enabled: typeof v.enabled === "boolean" ? v.enabled : DEFAULT_PREFS.enabled,
      opacity: typeof v.opacity === "number" && v.opacity >= 0.2 && v.opacity <= 1 ? v.opacity : DEFAULT_PREFS.opacity,
      area: (AREAS as readonly number[]).includes(v.area as number) ? (v.area as number) : DEFAULT_PREFS.area,
      size: SIZES.includes(v.size as DanmakuSize) ? (v.size as DanmakuSize) : DEFAULT_PREFS.size,
    };
  } catch {
    return DEFAULT_PREFS;
  }
}

function load(): DanmakuPrefs {
  try {
    return parsePrefs(localStorage.getItem(KEY));
  } catch {
    return DEFAULT_PREFS;
  }
}

export const useDanmakuPrefs = create<DanmakuPrefs & { set: (patch: Partial<DanmakuPrefs>) => void }>((set, get) => ({
  ...load(),
  set: (patch) => {
    set(patch);
    const { enabled, opacity, area, size } = get();
    try {
      localStorage.setItem(KEY, JSON.stringify({ enabled, opacity, area, size }));
    } catch {
      // 隐私模式等存不了时只在本次有效
    }
  },
}));
