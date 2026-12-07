import type { ReactNode } from "react";
import { Popover } from "radix-ui";
import { cn } from "@/lib/utils";

/**
 * 点击查看的说明气泡：替代只能悬停查看的 Tooltip / title，触屏和鼠标都能用。
 * children 是触发元素（会作为按钮渲染），content 是气泡内容。
 */
export function InfoTip({
  content,
  children,
  label,
  side = "top",
  className,
}: {
  content: ReactNode;
  children: ReactNode;
  /** 触发按钮的无障碍名称 */
  label: string;
  side?: "top" | "right" | "bottom" | "left";
  className?: string;
}) {
  return (
    <Popover.Root>
      <Popover.Trigger aria-label={label} className={cn("inline-flex items-center", className)} onClick={(e) => e.stopPropagation()}>
        {children}
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          side={side}
          sideOffset={8}
          collisionPadding={12}
          onClick={(e) => e.stopPropagation()}
          className="z-50 max-w-[min(320px,calc(100vw-24px))] animate-fade-in rounded-lg bg-overlay px-3 py-2.5 text-[13px] leading-relaxed text-fg shadow-pop backdrop-blur-xl max-md:text-sm"
        >
          {content}
          <Popover.Arrow className="fill-[var(--overlay)]" />
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
