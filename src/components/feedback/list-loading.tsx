import { Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { AnimeGridSkeleton } from "@/components/anime/anime-card";
import { Progress } from "@/components/ui/progress";
import type { ListProgress } from "@/types/anime";

/**
 * 已经先显示了取到的部分、还在取剩下的：列表上方一条细进度条，不挡内容。
 * 剩下的取到后列表会按热度重新排好
 */
export function ListLoadingBar({ name, progress }: { name: string; progress: ListProgress | null }) {
  const { t } = useTranslation();
  const value = progress ? Math.max(progress.done / Math.max(progress.total, 1), 0.04) : 0.04;
  return (
    <div role="status" aria-live="polite" className="mb-5 flex animate-fade-in items-center gap-3 rounded-xl border border-border bg-surface-2 px-4 py-2.5 shadow-card">
      <Loader2 className="size-4 shrink-0 animate-spin text-accent" />
      <span className="truncate text-[13px] font-medium text-fg">{t("freshness.loadingTitle", { name })}</span>
      <span className="shrink-0 text-[12px] text-fg-muted tabular-nums">
        {progress && progress.items > 0 ? t("freshness.loadingItems", { count: progress.items }) : ""}
        {progress && progress.total > 1 ? ` · ${t("freshness.loadingPages", { done: progress.done, total: progress.total })}` : ""}
      </span>
      <Progress value={value} className="ml-auto w-32 shrink-0" />
    </div>
  );
}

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
