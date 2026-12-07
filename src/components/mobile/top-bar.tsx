import type { ReactNode } from "react";
import { LogoMark } from "@/components/logo";
import { cn } from "@/lib/utils";

/**
 * 手机一级页顶栏：左侧应用图标，中间放搜索框（或标题），右侧图标操作。
 * 由 Page 的 `mobileHeader` 渲染在吸顶区，下面通常接一行 TextTabs。
 */
export function MobileTopBar({ children, title, actions, className }: { children?: ReactNode; title?: ReactNode; actions?: ReactNode; className?: string }) {
  return (
    <div className={cn("flex h-12 items-center gap-2.5 pr-2 pl-4", className)}>
      {title == null && <LogoMark className="size-8 shrink-0 rounded-full" />}
      {title != null ? <h1 className="min-w-0 flex-1 truncate text-xl font-bold">{title}</h1> : <div className="min-w-0 flex-1">{children}</div>}
      {actions && <div className="flex shrink-0 items-center">{actions}</div>}
    </div>
  );
}

/** 顶栏右侧的图标按钮（44px 点击区） */
export function TopBarIcon({ label, onClick, children, badge }: { label: string; onClick?: () => void; children: ReactNode; badge?: boolean }) {
  return (
    <button type="button" aria-label={label} onClick={onClick} className="relative flex size-11 items-center justify-center rounded-full text-fg active:bg-surface-3 [&_svg]:size-[22px]">
      {children}
      {badge && <span aria-hidden className="absolute top-2.5 right-2.5 size-2 rounded-full bg-accent" />}
    </button>
  );
}
