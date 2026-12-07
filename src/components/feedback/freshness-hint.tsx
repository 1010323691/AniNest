import { RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Tooltip } from "@/components/ui/tooltip";
import type { Freshness } from "@/hooks/useCacheFirst";
import { formatRelative } from "@/lib/format";
import { cn } from "@/lib/utils";

/** 列表数据的新旧提示与「立即更新」按钮：固定宽高的占位，文字变化不引起布局跳动 */
export function FreshnessHint({
  freshness,
  fetchedAt,
  busy,
  onRefresh,
  className,
  inline,
}: {
  freshness: Freshness;
  fetchedAt?: number;
  busy: boolean;
  onRefresh: () => void;
  className?: string;
  /** 跟在页面副标题后面：文字不占固定宽度，按钮小一号 */
  inline?: boolean;
}) {
  const { t, i18n } = useTranslation();
  const time = fetchedAt ? formatRelative(new Date(fetchedAt * 1000).toISOString(), i18n.language) : "";
  // 更新过程中文字保持不变，只有按钮图标转动
  const text = !fetchedAt ? "" : freshness === "failed" ? t("freshness.failed", { time }) : t("freshness.updated", { time });
  const label = busy ? t("freshness.refreshDisabled") : t("freshness.refreshNow");
  return (
    <div className={cn("flex shrink-0 items-center gap-1", className)}>
      <span className={cn("truncate tabular-nums", inline ? "" : "w-64 text-right text-[12px] text-fg-subtle")} aria-live="polite">
        {text}
      </span>
      <Tooltip content={label} side="bottom">
        <Button variant="ghost" size="icon" className={cn(inline ? "size-7" : "size-8", "mobile:size-10")} aria-label={label} disabled={busy} onClick={onRefresh}>
          <RefreshCw className={cn(busy && "animate-spin")} />
        </Button>
      </Tooltip>
    </div>
  );
}
