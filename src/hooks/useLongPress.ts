import { useRef, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent } from "react";

const DELAY = 500;
const MOVE_TOLERANCE = 10;

/**
 * 触屏长按：按住 500ms 不移动即触发（轻震），随后的 click 会被吞掉，避免长按松手又打开链接。
 * 只响应触摸；鼠标不触发。返回的处理器展开到目标元素上即可。
 */
export function useLongPress(onLongPress: (() => void) | undefined) {
  const timer = useRef<number | null>(null);
  const start = useRef<{ x: number; y: number } | null>(null);
  const fired = useRef(false);

  const clear = () => {
    if (timer.current) window.clearTimeout(timer.current);
    timer.current = null;
    start.current = null;
  };

  if (!onLongPress) return {};

  return {
    onPointerDown: (e: ReactPointerEvent) => {
      if (e.pointerType !== "touch") return;
      fired.current = false;
      start.current = { x: e.clientX, y: e.clientY };
      timer.current = window.setTimeout(() => {
        fired.current = true;
        navigator.vibrate?.(10);
        onLongPress();
      }, DELAY);
    },
    onPointerMove: (e: ReactPointerEvent) => {
      if (!start.current) return;
      if (Math.abs(e.clientX - start.current.x) > MOVE_TOLERANCE || Math.abs(e.clientY - start.current.y) > MOVE_TOLERANCE) clear();
    },
    onPointerUp: clear,
    onPointerCancel: clear,
    onClickCapture: (e: ReactMouseEvent) => {
      if (fired.current) {
        e.preventDefault();
        e.stopPropagation();
        fired.current = false;
      }
    },
    onContextMenu: (e: ReactMouseEvent) => {
      // 触屏长按会触发 contextmenu：交给上面的计时器处理
      if (start.current || fired.current) e.preventDefault();
    },
  };
}
