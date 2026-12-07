import { Switch as SwitchPrimitive } from "radix-ui";
import { cn } from "@/lib/utils";

export function Switch({ className, ...props }: SwitchPrimitive.SwitchProps) {
  return (
    <SwitchPrimitive.Root
      className={cn(
        "peer inline-flex h-[22px] w-10 shrink-0 cursor-pointer items-center rounded-full border border-transparent transition-colors duration-150",
        // 触屏：外观不变，点击区扩到 48×44
        "touch:relative touch:after:absolute touch:after:-inset-x-1 touch:after:-inset-y-[11px] touch:after:content-['']",
        "bg-border-strong data-[state=checked]:bg-accent disabled:cursor-not-allowed disabled:opacity-50",
        // 悬停：关闭态底色加深、开启态换主色悬停色，滑块略放大提示可拨动
        "enabled:hover:bg-fg-subtle enabled:data-[state=checked]:hover:bg-accent-hover [&:enabled:hover>span]:scale-105",
        className,
      )}
      {...props}
    >
      <SwitchPrimitive.Thumb className="pointer-events-none block size-[18px] translate-x-[1px] rounded-full bg-white shadow-sm transition-transform duration-150 ease-out data-[state=checked]:translate-x-[19px]" />
    </SwitchPrimitive.Root>
  );
}
