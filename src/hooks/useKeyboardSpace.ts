import { useEffect, useState, type RefObject } from "react";

/** 手机二级页吸顶标题的高度，另留一点间距 */
const TOP_GAP = 56;

/**
 * 把元素滚进可视区：上方避开吸顶标题，下方在 Android 独立版还要避开盖在页面上的键盘。
 * 不用平滑滚动：与输入框聚焦时的自动滚动同时发生，WebKit 里会停在半路
 */
export function revealField(el: Element) {
  const scroller = el.closest(".overflow-y-auto");
  if (!scroller) return;
  const box = el.getBoundingClientRect();
  const over = box.bottom - (window.innerHeight - (window.__aniIme ?? 0) - 12);
  const under = scroller.getBoundingClientRect().top + TOP_GAP - box.top;
  if (over > 0) scroller.scrollBy({ top: over });
  else if (under > 0) scroller.scrollBy({ top: -under });
}

/**
 * Android 独立版的键盘叠在 WebView 上、不缩小页面（原生视频位置不动），输入框会被盖住。
 * 返回键盘盖住的高度，供表单在底部留出可滚动的空间；键盘弹出或换输入框时把当前字段滚到键盘上方。
 * 其他平台由系统或浏览器处理，这里始终是 0
 */
export function useKeyboardSpace(root: RefObject<HTMLElement | null>): number {
  const [space, setSpace] = useState(() => window.__aniIme ?? 0);

  useEffect(() => {
    const read = () => setSpace(window.__aniIme ?? 0);
    window.addEventListener("ani-ime", read);
    return () => window.removeEventListener("ani-ime", read);
  }, []);

  useEffect(() => {
    const el = root.current;
    if (!el || space <= 0) return;
    const reveal = () => {
      const active = document.activeElement;
      if (!(active instanceof HTMLElement) || !el.contains(active)) return;
      // 连同字段下方的提示一起露出来
      revealField(active.closest("[data-field]") ?? active);
    };
    reveal();
    el.addEventListener("focusin", reveal);
    return () => el.removeEventListener("focusin", reveal);
  }, [root, space]);

  return space;
}
