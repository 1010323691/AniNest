import { ToggleGroup } from "radix-ui";
import { cn } from "@/lib/utils";

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
}

interface SegmentedProps<T extends string> {
  value: T;
  options: readonly SegmentedOption<T>[];
  onChange: (value: T) => void;
  "aria-label": string;
}

/** 少量互斥选项（≤4）使用分段控件，一眼可见、一次点击完成。 */
export function Segmented<T extends string>({ value, options, onChange, ...rest }: SegmentedProps<T>) {
  return (
    <ToggleGroup.Root
      type="single"
      value={value}
      onValueChange={(v) => v && onChange(v as T)}
      className="inline-flex rounded-md bg-surface-3 p-0.5"
      aria-label={rest["aria-label"]}
    >
      {options.map((o) => (
        <ToggleGroup.Item
          key={o.value}
          value={o.value}
          className={cn(
            "h-7 rounded-[5px] px-3 text-[13px] text-fg-muted transition-colors duration-150 hover:text-fg",
            "data-[state=on]:bg-surface-2 data-[state=on]:text-fg data-[state=on]:shadow-card",
          )}
        >
          {o.label}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  );
}
