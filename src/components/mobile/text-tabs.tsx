import { useEffect, useRef, type ReactNode } from "react";
import { cn } from "@/lib/utils";

export interface TextTabOption<T extends string> {
  value: T;
  label: ReactNode;
  /** 标签后的灰色小计数 */
  count?: number;
  /** 标签下方的小字（如时间表的日期） */
  sub?: ReactNode;
}

/**
 * 手机端文字 Tab：选中项加粗变主色，下方 18×3 短下划线；项多时横滑，选中项自动滚进视野。
 * `trailing` 固定在行尾（如「更早 ▾」）。`spread`：各项等分整行（如星期）。
 */
export function TextTabs<T extends string>({
  value,
  options,
  onChange,
  trailing,
  spread,
  className,
  "aria-label": label,
}: {
  value: T | "";
  options: readonly TextTabOption<T>[];
  onChange: (value: T) => void;
  trailing?: ReactNode;
  spread?: boolean;
  className?: string;
  "aria-label": string;
}) {
  const row = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = row.current?.querySelector<HTMLElement>('[aria-selected="true"]');
    el?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [value]);

  return (
    <div className={cn("flex items-stretch border-b border-border", className)}>
      <div ref={row} role="tablist" aria-label={label} className={cn("no-scrollbar flex min-w-0 flex-1 overflow-x-auto px-2", spread && "justify-between")}>
        {options.map((o) => {
          const on = o.value === value;
          return (
            <button
              key={o.value}
              type="button"
              role="tab"
              aria-selected={on}
              onClick={() => !on && onChange(o.value)}
              className={cn(
                "relative flex shrink-0 flex-col items-center justify-center px-2.5 whitespace-nowrap transition-colors",
                o.sub != null ? "h-14 min-w-11 gap-0.5" : "h-11",
                spread && "flex-1 px-0",
                on ? "font-bold text-accent" : "text-fg-muted",
              )}
            >
              <span className={cn("flex items-baseline gap-0.5", on ? "text-[17px]" : "text-base")}>
                {o.label}
                {o.count != null && <span className="text-[11px] font-normal text-fg-subtle tabular-nums">{o.count}</span>}
              </span>
              {o.sub != null && <span className={cn("text-[11px] font-normal tabular-nums", on ? "text-accent" : "text-fg-subtle")}>{o.sub}</span>}
              {on && <span aria-hidden className="absolute bottom-1 left-1/2 h-[3px] w-[18px] -translate-x-1/2 rounded-full bg-accent" />}
            </button>
          );
        })}
      </div>
      {trailing && <div className="flex shrink-0 items-center pr-2">{trailing}</div>}
    </div>
  );
}
