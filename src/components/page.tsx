import { useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ArrowDown, LoaderCircle } from "lucide-react";
import { useIsMobile } from "@/hooks/useMedia";
import { usePullToRefresh } from "@/hooks/usePullToRefresh";

interface PageProps {
  title: string;
  subtitle?: ReactNode;
  actions?: ReactNode;
  /** 手机上标题行右侧的图标操作（如「···」），PC 上不显示 */
  mobileActions?: ReactNode;
  /** 手机端下拉刷新 */
  onRefresh?: () => Promise<unknown>;
  /** 手机上替换标题区的吸顶头部（顶栏 + 文字 Tab），给了它就不再显示大标题与 actions */
  mobileHeader?: ReactNode;
  children: ReactNode;
}

/**
 * 页面容器：统一的标题区、内容宽度与滚动区域。
 * 手机上（< 768）：左右 16px、28px 大标题，操作区换到标题下方一行，底部给 Tab 栏让位，可下拉刷新。
 */
export function Page({ title, subtitle, actions, mobileActions, onRefresh, mobileHeader, children }: PageProps) {
  const { t } = useTranslation();
  const mobile = useIsMobile();
  const scroller = useRef<HTMLDivElement>(null);
  const { pull, refreshing, ready } = usePullToRefresh(scroller, onRefresh, mobile);

  return (
    <div ref={scroller} className="flex h-full flex-col overflow-y-auto overscroll-contain">
      {mobile && mobileHeader && <div className="sticky top-0 z-20 shrink-0 bg-surface">{mobileHeader}</div>}
      {mobile && onRefresh && (pull > 0 || refreshing) && (
        <div className="flex shrink-0 items-end justify-center overflow-hidden text-xs text-fg-muted" style={{ height: pull }} aria-live="polite">
          <span className="mb-2 flex items-center gap-1.5">
            {refreshing ? <LoaderCircle className="size-4 animate-spin" /> : <ArrowDown className="size-4 transition-transform" style={{ transform: ready ? "rotate(180deg)" : undefined }} />}
            {refreshing ? t("common.refreshing") : ready ? t("common.releaseToRefresh") : t("common.pullToRefresh")}
          </span>
        </div>
      )}
      <div className="mx-auto flex w-full max-w-[1400px] flex-1 flex-col px-8 pt-3 pb-10 mobile:px-3 mobile:pt-2.5 mobile:pb-[calc(5.5rem+env(safe-area-inset-bottom))]">
        {!(mobile && mobileHeader) && (
        <header className="mb-6 flex items-end justify-between gap-4 mobile:mb-4 mobile:flex-col mobile:items-stretch mobile:gap-3">
          <div className="flex min-w-0 items-start justify-between gap-2">
            <div className="min-w-0">
              <h1 className="text-[26px] leading-tight font-semibold tracking-tight mobile:text-[28px] mobile:font-bold">{title}</h1>
              {subtitle && <div className="mt-1 text-[13px] text-fg-muted mobile:text-xs">{subtitle}</div>}
            </div>
            {mobile && mobileActions && <div className="-mr-2 flex shrink-0 items-center">{mobileActions}</div>}
          </div>
          {actions && <div className="flex items-center gap-2 mobile:flex-wrap">{actions}</div>}
        </header>
        )}
        {children}
      </div>
    </div>
  );
}
