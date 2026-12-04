import type { ReactNode } from "react";

/** 页面容器：统一的标题区、内容宽度与滚动区域。 */
export function Page({ title, subtitle, actions, children }: { title: string; subtitle?: ReactNode; actions?: ReactNode; children: ReactNode }) {
  return (
    <div className="flex h-full flex-col overflow-y-auto">
      <div className="mx-auto flex w-full max-w-[1400px] flex-1 flex-col px-8 pt-3 pb-10">
        <header className="mb-6 flex items-end justify-between gap-4">
          <div>
            <h1 className="text-[26px] leading-tight font-semibold tracking-tight">{title}</h1>
            {subtitle && <div className="mt-1 text-[13px] text-fg-muted">{subtitle}</div>}
          </div>
          {actions && <div className="flex items-center gap-2">{actions}</div>}
        </header>
        {children}
      </div>
    </div>
  );
}
