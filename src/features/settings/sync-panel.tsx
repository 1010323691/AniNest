import { useTranslation } from "react-i18next";
import { RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { useCloudSyncAction, useCloudSyncStatus } from "@/hooks/useCloudSync";
import { cn } from "@/lib/utils";
import { formatRelative } from "@/lib/format";
import { ipc, localizeError } from "@/services/ipc";
import { toast } from "@/stores/toast";

/** 账号卡片里的同步一栏：开关、上次同步时间或失败原因、立即同步。换过账号时先问要不要合并 */
export function SyncPanel({ email }: { email: string }) {
  const { t, i18n } = useTranslation();
  const status = useCloudSyncStatus().data;
  const now = useCloudSyncAction(ipc.cloudSyncNow);
  const adopt = useCloudSyncAction(ipc.cloudSyncAdopt);
  const toggle = useCloudSyncAction(ipc.setCloudSync);
  if (status?.previousAccount) {
    return (
      <div className="flex flex-col gap-3 border-t border-border p-4 @xl:flex-row @xl:items-center @xl:px-5">
        <p className="min-w-0 flex-1 text-[13px] leading-5 text-fg-muted">
          <span className="block font-medium text-fg">{t("settings.account.syncOtherTitle")}</span>
          <span className="break-words">{t("settings.account.syncOtherDesc", { previous: status.previousAccount, email })}</span>
        </p>
        <Button variant="outline" size="sm" loading={adopt.isPending} onClick={() => adopt.mutate(undefined, { onError: (e) => toast.error(t("common.errorTitle"), e.message) })} className="shrink-0 self-start mobile:h-10 @xl:self-center">
          {t("settings.account.syncMerge")}
        </Button>
      </div>
    );
  }

  // 状态还没读到时先占好位置，读到后不推动下方内容
  const syncing = status?.syncing || now.isPending;
  const failed = status?.enabled && !syncing && status.error != null;
  const text = !status
    ? "\u00a0"
    : !status.enabled
    ? t("settings.account.syncOff")
    : syncing
      ? t("settings.account.syncing")
      : failed && status.error
        ? t("settings.account.syncFailed", { reason: localizeError(status.error).message })
        : status.lastSyncedAt
          ? t("settings.account.syncedAt", { time: formatRelative(new Date(status.lastSyncedAt).toISOString(), i18n.language) })
          : t("settings.account.syncWaiting");
  return (
    <div className="flex items-center gap-3 border-t border-border p-4 @xl:px-5">
      <div className="min-w-0 flex-1">
        <label htmlFor="cloud-sync" className="text-[14px] font-medium">
          {t("settings.account.sync")}
        </label>
        <p role="status" className={cn("mt-0.5 text-xs leading-[18px]", failed ? "text-danger" : "text-fg-muted")}>
          {text}
        </p>
      </div>
      {status?.enabled && (
        <Button variant="ghost" size="icon" aria-label={t("settings.account.syncNow")} title={t("settings.account.syncNow")} disabled={syncing} onClick={() => now.mutate()} className="shrink-0">
          <RefreshCw className={cn("size-4", syncing && "animate-spin")} />
        </Button>
      )}
      <Switch
        id="cloud-sync"
        checked={status?.enabled ?? true}
        disabled={!status || toggle.isPending}
        onCheckedChange={(on) => toggle.mutate(on, { onError: (e) => toast.error(t("common.errorTitle"), e.message) })}
      />
    </div>
  );
}
