import { ArrowUp, RefreshCw } from "lucide-react";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Tooltip } from "@/components/ui/tooltip";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import { cn } from "@/lib/utils";
import { useUpdateStore } from "./update-store";

/**
 * 侧栏底部的版本与更新入口。
 * 平时是一行低调的「检查更新 · v版本号」，点一下手动检查；发现新版本后变成粉色的「有新版本」，点开更新窗口；
 * 下载、安装期间显示进度。收起侧栏时只剩图标，有新版本时带一个小红点。
 */
export function UpdateEntry({ collapsed }: { collapsed: boolean }) {
  const { t } = useTranslation();
  const { info, phase, progress, check, skipped } = useUpdateStore();
  const appInfo = useQuery({ queryKey: queryKeys.appInfo, queryFn: ipc.getAppInfo, staleTime: Infinity });
  const version = info?.currentVersion ?? appInfo.data?.version;
  const busy = phase === "downloading" || phase === "installing";
  // 用户跳过的版本不再高亮；手动检查仍会弹出更新窗口
  const available = !!info && info.version !== skipped;
  const checking = phase === "checking";

  const onClick = () => {
    if (available) return useUpdateStore.setState({ open: true });
    void check(true)
      .then((found) => !found && toast.success(t("updater.upToDate"), version ? `v${version}` : undefined))
      .catch((e: AppError) => toast.error(t("updater.checkFailed"), e.message));
  };

  const percent = progress?.total ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100)) : null;
  const label = busy ? t("updater.updating") : available ? t("updater.available") : t("updater.check");
  const detail = busy ? (percent != null && phase === "downloading" ? `${percent}%` : null) : available ? `v${info.version}` : version ? `v${version}` : null;

  const button = (
    <button
      type="button"
      onClick={onClick}
      disabled={checking}
      aria-label={collapsed ? [label, detail].filter(Boolean).join(" ") : undefined}
      className={cn(
        "group relative flex h-10 w-full cursor-pointer items-center gap-3 rounded-lg px-3 text-left text-[14px] transition-[color,background-color,transform] duration-100 active:scale-[0.98] disabled:cursor-default",
        collapsed && "justify-center px-0",
        // 有新版本时常驻浅粉底，悬停再加深一点；平时与导航项同款悬停
        available || busy ? "bg-accent-soft text-accent hover:bg-accent/20" : "text-fg-subtle hover:bg-accent-soft hover:text-accent",
      )}
    >
      {available || busy ? (
        <span className="relative flex size-[18px] shrink-0 items-center justify-center rounded-full bg-accent text-white">
          <ArrowUp className="size-3" strokeWidth={2.6} />
        </span>
      ) : (
        <RefreshCw
          className={cn("size-[18px] shrink-0 transition-transform duration-300", checking ? "animate-spin" : "group-hover:rotate-90")}
          strokeWidth={1.8}
        />
      )}
      {collapsed && available && !busy && <span aria-hidden className="absolute top-2 right-3.5 size-2 rounded-full bg-accent ring-2 ring-surface" />}
      {!collapsed && (
        <>
          <span className={cn("truncate", (available || busy) && "font-medium")}>{label}</span>
          {detail && (
            <span
              className={cn(
                "ml-auto shrink-0 text-[11px] tabular-nums",
                available || busy ? "rounded-full bg-accent px-1.5 py-px font-medium text-white" : "text-fg-subtle/80 group-hover:text-accent/70",
              )}
            >
              {detail}
            </span>
          )}
        </>
      )}
      {busy && percent != null && !collapsed && (
        <span aria-hidden className="absolute right-3 bottom-1 left-3 h-0.5 overflow-hidden rounded-full bg-accent/20">
          <span className="block h-full bg-accent transition-[width] duration-300" style={{ width: `${percent}%` }} />
        </span>
      )}
    </button>
  );
  return collapsed ? <Tooltip content={[label, detail].filter(Boolean).join(" · ")}>{button}</Tooltip> : button;
}
