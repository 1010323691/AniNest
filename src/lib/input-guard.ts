/**
 * 屏蔽浏览器 / WebView 自带的鼠标行为，让桌面端和网页端都更像原生应用：
 * - 右键菜单：全局禁用；输入框、文本域、可编辑区域，以及已选中的可复制文字保留，方便右键复制粘贴。
 * - 修饰键（Ctrl / ⌘ / Shift / Alt）+ 左键点链接：不再新开标签页、新窗口或下载；
 *   应用内的 hash 链接按普通点击处理，照常跳转。
 * - 中键：不再新开标签页，也不触发自动滚动。
 */

const EDITABLE = 'input, textarea, select, [contenteditable=""], [contenteditable="true"]';

function editable(target: EventTarget | null) {
  return target instanceof Element && !!target.closest(EDITABLE);
}

/** 在标了 data-selectable 的文字上已选中内容：保留右键菜单，方便复制 */
function copyingSelection(target: EventTarget | null) {
  return target instanceof Element && !!target.closest("[data-selectable]") && !!window.getSelection()?.toString();
}

function onContextMenu(e: MouseEvent) {
  if (!editable(e.target) && !copyingSelection(e.target)) e.preventDefault();
}

function onClick(e: MouseEvent) {
  if (e.button !== 0 || !(e.ctrlKey || e.metaKey || e.shiftKey || e.altKey)) return;
  const link = e.target instanceof Element ? e.target.closest<HTMLAnchorElement>("a[href]") : null;
  if (!link) return;
  e.preventDefault();
  const href = link.getAttribute("href") ?? "";
  // 修饰键点击应用内链接时按普通点击处理；外链本来就由应用自行打开，这里只拦默认行为
  if (href.startsWith("#") && link.target !== "_blank") window.location.hash = href;
}

function onMiddle(e: MouseEvent) {
  if (e.button === 1) e.preventDefault();
}

export function installInputGuard() {
  // 捕获阶段注册，保证先于页面里的处理器拿到事件
  window.addEventListener("contextmenu", onContextMenu, { capture: true });
  window.addEventListener("click", onClick, { capture: true });
  window.addEventListener("mousedown", onMiddle, { capture: true });
  window.addEventListener("auxclick", onMiddle, { capture: true });
}
