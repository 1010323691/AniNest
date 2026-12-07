import { useEffect, useRef, type ReactNode } from "react";
import { cn } from "@/lib/utils";

export interface ChipOption<T extends string> {
  value: T;
  label: ReactNode;
  /** 标签后的灰色计数 */
  count?: number;
}

/**
 * 手机端横滑 Chip 行：替代项数较多的分段控件和筛选按钮组。
 * 选中项自动滚进视野；右侧渐隐提示还能继续横滑。`trailing` 放在行尾（如「更早」下拉）。
 */
export function ChipScroller<T extends string>({
  value,
  options,
  onChange,
  trailing,
  className,
  "aria-label": label,
}: {
  value: T | "";
  options: readonly ChipOption<T>[];
  onChange: (value: T) => void;
  trailing?: ReactNode;
  className?: string;
  "aria-label": string;
}) {
  const row = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = row.current?.querySelector<HTMLElement>('[aria-checked="true"]');
    el?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [value]);

  return (
    <div
      ref={row}
      role="radiogroup"
      aria-label={label}
      className={cn(
        "no-scrollbar -mx-4 flex items-center gap-2 overflow-x-auto px-4 [mask-image:linear-gradient(90deg,#000_88%,transparent)]",
        className,
      )}
    >
      {options.map((o) => {
        const on = o.value === value;
        return (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={on}
            onClick={() => !on && onChange(o.value)}
            className={cn(
              "flex h-9 shrink-0 items-center gap-1 rounded-full border px-3.5 text-sm whitespace-nowrap transition-colors active:scale-[0.97]",
              on ? "border-accent bg-accent font-semibold text-accent-fg" : "border-border-strong bg-surface-2 text-fg",
            )}
          >
            {o.label}
            {o.count != null && <span className={cn("text-xs tabular-nums", on ? "text-accent-fg/80" : "text-fg-muted")}>{o.count}</span>}
          </button>
        );
      })}
      {trailing && <div className="shrink-0 pr-4">{trailing}</div>}
    </div>
  );
}
