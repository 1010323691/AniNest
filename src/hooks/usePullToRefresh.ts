import { useEffect, useRef, useState, type RefObject } from "react";

const TRIGGER = 64;
const MAX = 96;

/**
 * 手机端下拉刷新：滚动容器在顶部时向下拖动超过 64px 松手即刷新。
 * 返回当前下拉距离（用于画提示）和是否正在刷新。
 */
export function usePullToRefresh(ref: RefObject<HTMLElement | null>, onRefresh: (() => Promise<unknown>) | undefined, enabled: boolean) {
  const [pull, setPull] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  const cb = useRef(onRefresh);
  cb.current = onRefresh;

  useEffect(() => {
    const el = ref.current;
    if (!el || !enabled || !cb.current) return;
    let startY: number | null = null;
    let startX = 0;
    /** 本次手势是否已判定为纵向下拉：判定前不拦截，横滑（头图轮播、横滑 Tab 等）交给浏览器 */
    let pulling = false;
    let dist = 0;

    const onStart = (e: TouchEvent) => {
      startY = el.scrollTop <= 0 ? e.touches[0]!.clientY : null;
      startX = e.touches[0]!.clientX;
      pulling = false;
      dist = 0;
    };
    const onMove = (e: TouchEvent) => {
      if (startY === null) return;
      const dy = e.touches[0]!.clientY - startY;
      if (!pulling) {
        const dx = Math.abs(e.touches[0]!.clientX - startX);
        // 移动不足 8px 先不判定；横向为主则放弃本次下拉
        if (Math.max(dx, Math.abs(dy)) < 8) return;
        if (dx >= Math.abs(dy)) {
          startY = null;
          return;
        }
        pulling = true;
      }
      if (dy <= 0 || el.scrollTop > 0) {
        if (dist) setPull((dist = 0));
        return;
      }
      // 阻尼：越拉越难
      dist = Math.min(MAX, dy * 0.5);
      setPull(dist);
      if (e.cancelable) e.preventDefault();
    };
    const onEnd = () => {
      if (startY !== null && dist >= TRIGGER && cb.current) {
        setRefreshing(true);
        setPull(TRIGGER * 0.75);
        void cb.current().finally(() => {
          setRefreshing(false);
          setPull(0);
        });
      } else setPull(0);
      startY = null;
      dist = 0;
    };
    el.addEventListener("touchstart", onStart, { passive: true });
    el.addEventListener("touchmove", onMove, { passive: false });
    el.addEventListener("touchend", onEnd);
    el.addEventListener("touchcancel", onEnd);
    return () => {
      el.removeEventListener("touchstart", onStart);
      el.removeEventListener("touchmove", onMove);
      el.removeEventListener("touchend", onEnd);
      el.removeEventListener("touchcancel", onEnd);
    };
  }, [ref, enabled, !!onRefresh]);

  return { pull, refreshing, ready: pull >= TRIGGER };
}
