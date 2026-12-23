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
  /** 占满整行、略高，用作表单顶部的切换 */
  block?: boolean;
}

/** 少量互斥选项（≤4）使用分段控件，一眼可见、一次点击完成。 */
export function Segmented<T extends string>({ value, options, onChange, block, ...rest }: SegmentedProps<T>) {
  return (
    <ToggleGroup.Root
      type="single"
      value={value}
      onValueChange={(v) => v && onChange(v as T)}
      className={cn("inline-flex rounded-md bg-surface-3 p-0.5 mobile:flex mobile:w-full mobile:min-w-0 mobile:self-stretch mobile:rounded-lg", block && "flex w-full rounded-lg")}
      aria-label={rest["aria-label"]}
    >
      {options.map((o) => (
        <ToggleGroup.Item
          key={o.value}
          value={o.value}
          className={cn(
            // 未选中的项悬停时浮起一层半透明底，提示可点；选中项本身已是白底，不再变化
            "h-7 cursor-pointer rounded-[5px] px-3 text-[13px] text-fg-muted transition-[color,background-color,transform] duration-150 mobile:h-10 mobile:flex-1 mobile:px-2 mobile:text-sm mobile:rounded-md whitespace-nowrap",
            "hover:bg-surface-2/55 hover:text-fg active:scale-[0.97]",
            "data-[state=on]:cursor-default data-[state=on]:bg-surface-2 data-[state=on]:text-fg data-[state=on]:shadow-card data-[state=on]:active:scale-100",
            block && "h-8 touch:h-10 flex-1 rounded-md font-medium dark:data-[state=on]:bg-border-strong",
          )}
        >
          {o.label}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  );
}
