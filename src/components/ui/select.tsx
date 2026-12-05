import { Select as SelectPrimitive } from "radix-ui";
import { Check, ChevronDown } from "lucide-react";
import { cn } from "@/lib/utils";

interface SelectProps<T extends string> {
  /** 空字符串表示未选择，显示 placeholder */
  value: T | "";
  placeholder?: string;
  options: readonly { value: T; label: string }[];
  onChange: (value: T) => void;
  "aria-label": string;
  className?: string;
}

export function Select<T extends string>({ value, options, onChange, className, placeholder, ...rest }: SelectProps<T>) {
  return (
    <SelectPrimitive.Root value={value} onValueChange={(v) => onChange(v as T)}>
      <SelectPrimitive.Trigger
        aria-label={rest["aria-label"]}
        className={cn(
          // 悬停与输入框一致：边框加深；展开时边框变成强调色
          "group inline-flex h-8 min-w-36 cursor-pointer items-center justify-between gap-2 rounded-md border border-border-strong bg-surface-2 px-3 text-[13px] text-fg transition-colors",
          "hover:border-fg-subtle hover:bg-surface-3/50 focus-visible:border-accent focus-visible:outline-none data-[state=open]:border-accent",
          className,
        )}
      >
        <SelectPrimitive.Value placeholder={placeholder} />
        <SelectPrimitive.Icon>
          <ChevronDown className="size-4 text-fg-subtle transition-[color,transform] duration-200 group-hover:text-fg-muted group-data-[state=open]:rotate-180 group-data-[state=open]:text-accent" />
        </SelectPrimitive.Icon>
      </SelectPrimitive.Trigger>
      <SelectPrimitive.Portal>
        <SelectPrimitive.Content
          position="popper"
          sideOffset={4}
          className="z-50 max-h-[min(360px,var(--radix-select-content-available-height))] min-w-[var(--radix-select-trigger-width)] animate-pop-in overflow-y-auto rounded-lg border border-border-strong bg-overlay p-1 shadow-pop backdrop-blur-xl"
        >
          <SelectPrimitive.Viewport>
            {options.map((o) => (
              <SelectPrimitive.Item
                key={o.value}
                value={o.value}
                className="relative flex h-8 cursor-pointer items-center rounded-md pr-8 pl-3 text-[13px] text-fg outline-none select-none data-[highlighted]:bg-surface-3"
              >
                <SelectPrimitive.ItemText>{o.label}</SelectPrimitive.ItemText>
                <SelectPrimitive.ItemIndicator className="absolute right-2">
                  <Check className="size-4 text-accent" />
                </SelectPrimitive.ItemIndicator>
              </SelectPrimitive.Item>
            ))}
          </SelectPrimitive.Viewport>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  );
}
