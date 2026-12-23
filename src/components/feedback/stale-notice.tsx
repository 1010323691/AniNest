import { CloudOff } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { Freshness } from "@/hooks/useCacheFirst";
import { formatRelative } from "@/lib/format";
import { cn } from "@/lib/utils";

/** 番剧资料更新失败、显示的是本地旧资料时的一行提示；更新中或已是最新时不显示 */
export function StaleNotice({ freshness, fetchedAt, className }: { freshness: Freshness; fetchedAt?: number; className?: string }) {
  const { t, i18n } = useTranslation();
  if (freshness !== "failed") return null;
  return (
    <p role="status" className={cn("flex items-center gap-2 rounded-lg bg-surface-3/70 px-3 py-2 text-[13px] text-fg-muted", className)}>
      <CloudOff className="size-4 shrink-0" />
      <span className="min-w-0">{fetchedAt ? t("freshness.failed", { time: formatRelative(new Date(fetchedAt * 1000).toISOString(), i18n.language) }) : t("freshness.basicOnly")}</span>
    </p>
  );
}
