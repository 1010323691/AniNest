import { useSyncExternalStore } from "react";
import { isWeb, isAndroid } from "@/services/runtime";

/** 手机布局：宽度 < 768，或横屏手机（高度 ≤ 500 的触屏设备）。与 globals.css 重定义的 `mobile:` 一致 */
export const MOBILE_QUERY = "(max-width: 767.98px), (max-height: 500px) and (hover: none) and (pointer: coarse)";
/** 触屏设备：没有悬停、指针粗。与 globals.css 的 `touch:` 变体一致 */
export const TOUCH_QUERY = "(hover: none) and (pointer: coarse)";
/** 平板竖屏：宽度 < 1024 的触屏设备。与 globals.css 的 `tablet:` 变体一致 */
export const TABLET_QUERY = "(min-width: 768px) and (max-width: 1023.98px) and (min-height: 501px) and (hover: none) and (pointer: coarse)";

function useMediaQuery(query: string): boolean {
  return useSyncExternalStore(
    (cb) => {
      const m = window.matchMedia(query);
      m.addEventListener("change", cb);
      return () => m.removeEventListener("change", cb);
    },
    () => window.matchMedia(query).matches,
    () => false,
  );
}

/** 手机布局（网页版及 Android；桌面窗口最小宽 960，不会进入） */
export function useIsMobile(): boolean {
  const narrow = useMediaQuery(MOBILE_QUERY);
  return isAndroid || (isWeb && narrow);
}

/** 触屏设备：悬停才出现的操作改为常显，并启用长按与手势 */
export function useIsTouch(): boolean {
  return useMediaQuery(TOUCH_QUERY);
}

/** 平板竖屏触屏：沿用 PC 布局，只做少量修正 */
export function useIsTabletTouch(): boolean {
  return useMediaQuery(TABLET_QUERY);
}

/** 非 React 场景下判断当前是否为手机布局 */
export const isMobileNow = () => isAndroid || isWeb && window.matchMedia(MOBILE_QUERY).matches;
