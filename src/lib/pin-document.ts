/**
 * 页面只在内部容器里滚动，文档本身不滚动（body overflow: hidden）。
 * iOS 旋转屏幕、弹出或收起键盘后，常把文档留在偏移位置：整页上移、顶部被切、底部露出黑边，
 * 之后再弹键盘还会叠加。没有输入框聚焦时把文档复位到顶部；正在输入时交给系统，
 * 以免把输入框挡在键盘后面（发弹幕的输入条另由 usePinnedPage 处理）。
 */
// 只认会弹出键盘的文字输入；滑块、开关、按钮点过后也会留着焦点，不能挡住复位
const EDITABLE =
  'input:not([type="range"], [type="checkbox"], [type="radio"], [type="button"], [type="submit"], [type="reset"], [type="file"], [type="color"], [type="image"], [type="hidden"]), textarea, [contenteditable]:not([contenteditable="false"])';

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
