/**
 * 页面只在内部容器里滚动，文档本身不滚动（body overflow: hidden）。
 * iOS 旋转屏幕、弹出或收起键盘后，常把文档留在偏移位置：整页上移、顶部被切、底部露出黑边，
 * 之后再弹键盘还会叠加。没有输入框聚焦时把文档复位到顶部；正在输入时交给系统，
 * 以免把输入框挡在键盘后面（发弹幕的输入条另由 usePinnedPage 处理）。
 */
const EDITABLE = 'input, textarea, select, [contenteditable=""], [contenteditable="true"]';

function reset() {
  if (window.scrollX === 0 && window.scrollY === 0) return;
  if (document.activeElement?.closest(EDITABLE)) return;
  window.scrollTo(0, 0);
}

export function installDocumentPin() {
  window.addEventListener("scroll", reset, { passive: true });
  window.addEventListener("resize", reset);
  window.addEventListener("orientationchange", () => setTimeout(reset, 300));
  window.visualViewport?.addEventListener("resize", reset);
  // 键盘收起的动画结束后才知道最终位置
  document.addEventListener("focusout", () => setTimeout(reset, 300));
}
