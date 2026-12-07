import type { ButtonHTMLAttributes } from "react";
import { cn } from "@/lib/utils";

export function Chip({ active, className, ...props }: ButtonHTMLAttributes<HTMLButtonElement> & { active?: boolean }) {
  return (
    <button
      type="button"
      aria-pressed={active}
      className={cn(
        "h-8 shrink-0 rounded-full border px-3.5 text-[13px] whitespace-nowrap transition-colors duration-150 mobile:h-9 mobile:px-4 mobile:text-sm",
        active ? "border-transparent bg-fg text-bg font-medium" : "border-border-strong text-fg-muted hover:bg-surface-3 hover:text-fg",
        className,
      )}
      {...props}
    />
  );
}
