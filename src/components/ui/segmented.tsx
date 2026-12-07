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
      className="inline-flex rounded-md bg-surface-3 p-0.5 max-md:flex max-md:w-full max-md:rounded-lg"
      aria-label={rest["aria-label"]}
    >
      {options.map((o) => (
        <ToggleGroup.Item
          key={o.value}
          value={o.value}
          className={cn(
            // 未选中的项悬停时浮起一层半透明底，提示可点；选中项本身已是白底，不再变化
            "h-7 cursor-pointer rounded-[5px] px-3 text-[13px] text-fg-muted transition-[color,background-color,transform] duration-150 max-md:h-9 max-md:flex-1 max-md:px-2 max-md:text-sm max-md:rounded-md",
            "hover:bg-surface-2/55 hover:text-fg active:scale-[0.97]",
            "data-[state=on]:cursor-default data-[state=on]:bg-surface-2 data-[state=on]:text-fg data-[state=on]:shadow-card data-[state=on]:active:scale-100",
          )}
        >
          {o.label}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  );
}
