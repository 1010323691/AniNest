import { useEffect, useState, type RefObject } from "react";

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
      const field = active.closest("[data-field]") ?? active;
      const over = field.getBoundingClientRect().bottom - (window.innerHeight - space - 12);
      if (over > 0) active.closest(".overflow-y-auto")?.scrollBy({ top: over, behavior: "smooth" });
    };
    reveal();
    el.addEventListener("focusin", reveal);
    return () => el.removeEventListener("focusin", reveal);
  }, [root, space]);

  return space;
}
