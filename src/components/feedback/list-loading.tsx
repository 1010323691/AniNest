import { Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { AnimeGridSkeleton } from "@/components/anime/anime-card";
import { Progress } from "@/components/ui/progress";
import type { ListProgress } from "@/types/anime";

/**
 * 没有缓存时的首次获取：骨架屏上叠一张进度卡，说明在取什么、取到哪里。
 * 卡片绝对定位，数据到来后整块换成列表，不引起布局跳动。
 */
export function ListLoading({ name, progress, count }: { name: string; progress: ListProgress | null; count?: number }) {
  const { t } = useTranslation();
  // 第一页回来前给一点起始进度，让用户看到已经开始
  const value = progress ? Math.max(progress.done / Math.max(progress.total, 1), 0.04) : 0.04;
  return (
    <div className="relative">
      <AnimeGridSkeleton count={count} />
      <div className="absolute inset-x-0 top-24 flex justify-center px-4">
        <div role="status" aria-live="polite" className="w-[22rem] max-w-full rounded-xl border border-border bg-surface-2 px-6 py-5 shadow-pop">
          <div className="flex items-center gap-2.5 text-[14px] font-medium text-fg">
            <Loader2 className="size-4 shrink-0 animate-spin text-accent" />
            <span className="truncate">{t("freshness.loadingTitle", { name })}</span>
          </div>
          <Progress value={value} className="mt-4" />
          <div className="mt-2.5 flex h-4 justify-between text-[12px] text-fg-muted tabular-nums">
            <span>{progress && progress.done > 0 ? t("freshness.loadingItems", { count: progress.items }) : t("freshness.loadingStart")}</span>
            <span>{progress && progress.total > 1 ? t("freshness.loadingPages", { done: progress.done, total: progress.total }) : ""}</span>
          </div>
          <p className="mt-3 text-[12px] leading-relaxed text-fg-subtle">{t("freshness.loadingHint")}</p>
        </div>
      </div>
    </div>
  );
}
