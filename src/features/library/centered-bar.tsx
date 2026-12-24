import { useCallback, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { cn } from "@/lib/utils";

/** 中间内容与两侧按钮组之间至少空出的距离（CSS 像素） */
const GAP = 12;

interface Props {
  className?: string;
  left: ReactNode;
  right: ReactNode;
  /** 摆在整行正中的内容（弹幕输入框） */
  children?: ReactNode;
  /** 中间内容的最小、最大宽度 */
  min: number;
  max: number;
  /** 正中放不下时单独占一行的高度（含与按钮行的间距）；不给就填满两侧之间的空当 */
  stack?: number;
  /** 单独占一行时多出的高度，没有就是 0。浮在工具栏上方的按钮据此让位 */
  onStack?: (height: number) => void;
}

/**
 * 左右按钮组加正中内容的一行。左右两组不等宽，用 flex 会把中间挤偏，所以量出两侧宽度后按整行居中。
 * 三种摆法共用同一个节点，切换时不丢正在输入的文字。
 */
export function CenteredBar({ className, left, right, children, min, max, stack, onStack }: Props) {
  const row = useRef<HTMLDivElement>(null);
  const leftRef = useRef<HTMLDivElement>(null);
  const rightRef = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ row: 0, left: 0, right: 0 });

  // offsetWidth 不受网页全屏旋转（CSS transform）影响
  const read = useCallback(() => {
    const [r, a, b] = [row, leftRef, rightRef].map((ref) => ref.current?.offsetWidth ?? 0) as [number, number, number];
    setSize((s) => (s.row === r && s.left === a && s.right === b ? s : { row: r, left: a, right: b }));
  }, []);
  // 每次渲染后马上量：切换全屏、旋转时 ResizeObserver 要等下一次绘制，会先闪一下旧位置
  useLayoutEffect(read);
  // 窗口尺寸变化不经过渲染，由它补上
  useLayoutEffect(() => {
    const obs = new ResizeObserver(read);
    for (const ref of [row, leftRef, rightRef]) if (ref.current) obs.observe(ref.current);
    return () => obs.disconnect();
  }, [read]);

  const room = size.row - 2 * (Math.max(size.left, size.right) + GAP);
  const fits = room >= min;
  const stacked = !fits && stack != null;
  const extra = children && stacked ? stack : 0;
  useLayoutEffect(() => onStack?.(extra), [onStack, extra]);
  const width = Math.max(0, Math.floor(Math.min(max, fits ? room : stacked ? size.row : size.row - size.left - size.right - 2 * GAP)));
  // 中点用百分比定：切换布局时宽度晚一拍更新，输入框也不会先偏到一边
  const start = fits || stacked ? `calc(50% - ${width / 2}px)` : size.left + GAP;

  return (
    <div className="relative" style={extra ? { paddingTop: extra } : undefined}>
      <div ref={row} className={cn("flex items-center justify-between", className)}>
        <div ref={leftRef} className="flex shrink-0 items-center">
          {left}
        </div>
        {children && (
          <div data-danmaku-slot={stacked ? "stacked" : "inline"} className={cn("group/slot absolute flex items-center", stacked ? "top-0" : "inset-y-0")} style={{ left: start, width }}>
            {children}
          </div>
        )}
        <div ref={rightRef} className="flex shrink-0 items-center">
          {right}
        </div>
      </div>
    </div>
  );
}
