import { useNavigate } from "react-router";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { AlertTriangle, CheckCircle2, CloudOff, Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/segmented";
import { SettingRow, SettingsSection } from "@/features/settings/components";
import { useUpdateSettings } from "@/hooks/useSettings";
import { useWatchStatus } from "@/hooks/useWatchMode";
import { queryKeys } from "@/services/queryClient";
import type { StorageIssue } from "@/types/app";
import type { Settings, WatchMode } from "@/types/settings";

/**
 * 「当前运行模式」：宿主的业务模式（资源库 / 在线追番），三端都有。
 * 与桌面版的「本地一体 / 远程客户端」是两回事：这里改的是当前连接宿主的设置，热生效、不用重启。
 * 显示的是宿主已提交的模式，切换请求返回前不提前改掉。
 */
export function WatchModeSection({ settings: s }: { settings: Settings }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const status = useWatchStatus();
  const { patch, isPending } = useUpdateSettings();
  const mode: WatchMode = s.general.watchMode ?? "library";

  const switchTo = async (next: WatchMode) => {
    if (next === mode) return;
    await patch("general", { watchMode: next });
    void qc.invalidateQueries({ queryKey: queryKeys.watchStatus });
  };
  const confirmDirs = async () => {
    await patch("storage", { dirsConfirmed: true });
    void qc.invalidateQueries({ queryKey: queryKeys.watchStatus });
  };

  const st = status.data;
  return (
    <SettingsSection id="settings-watch-mode" title={t("watchMode.title")}>
      <SettingRow label={t("watchMode.mode")} hint={t(mode === "online" ? "watchMode.onlineHint" : "watchMode.libraryHint")}>
        {status.unsupported ? (
          <span className="text-[13px] text-fg-muted">{t("watchMode.library")}</span>
        ) : (
          <Segmented<WatchMode>
            aria-label={t("watchMode.mode")}
            value={mode}
            onChange={(v) => void switchTo(v)}
            options={[
              { value: "library", label: t("watchMode.library") },
              { value: "online", label: t("watchMode.online") },
            ]}
          />
        )}
      </SettingRow>
      <div className="flex min-h-12 items-start gap-2 px-5 py-3 text-[13px] leading-relaxed mobile:px-4">
        {status.unsupported ? (
          <>
            <CloudOff className="mt-0.5 size-4 shrink-0 text-fg-subtle" />
            <span className="text-fg-muted">{t("watchMode.unsupported")}</span>
          </>
        ) : status.isPending || isPending ? (
          <>
            <Loader2 className="mt-0.5 size-4 shrink-0 animate-spin text-fg-subtle" />
            <span className="text-fg-muted">{t("watchMode.checking")}</span>
          </>
        ) : status.error ? (
          <>
            <AlertTriangle className="mt-0.5 size-4 shrink-0 text-danger" />
            <span className="text-danger">{t("watchMode.statusFailed", { message: status.error.message })}</span>
          </>
        ) : st ? (
          <StatusLine status={st} onConfirmDirs={() => void confirmDirs()} />
        ) : null}
      </div>
    </SettingsSection>
  );
}

function StatusLine({ status, onConfirmDirs }: { status: NonNullable<ReturnType<typeof useWatchStatus>["data"]>; onConfirmDirs: () => void }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const goStorage = () => {
    const section = document.getElementById("settings-storage");
    if (section) section.scrollIntoView({ behavior: "smooth" });
    else void navigate("/settings/storage");
  };
  if (status.gate === "online") {
    return (
      <>
        <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-mint" />
        <span className="text-fg-muted">{t(status.onlineSupported ? "watchMode.onlineActive" : "watchMode.engineMissing")}</span>
      </>
    );
  }
  if (status.gate === "open") {
    return (
      <>
        <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-mint" />
        <span className="text-fg-muted">{t("watchMode.autoDownloadOn")}</span>
      </>
    );
  }
  const unconfirmed = status.storage.issues.some((i) => i.code === "unconfirmed");
  return (
    <>
      <AlertTriangle className="mt-0.5 size-4 shrink-0 text-warning" />
      <div className="flex min-w-0 flex-1 flex-col gap-2">
        <span>{t("watchMode.storageNotReady")}</span>
        {status.storage.issues.map((issue, i) => (
          <IssueText key={i} issue={issue} />
        ))}
        <div className="flex flex-wrap gap-2">
          {unconfirmed && (
            <Button size="sm" variant="primary" onClick={onConfirmDirs}>
              {t("watchMode.confirmDirs")}
            </Button>
          )}
          <Button size="sm" variant="secondary" onClick={goStorage}>
            {t("watchMode.openStorage")}
          </Button>
        </div>
      </div>
    </>
  );
}

function IssueText({ issue }: { issue: StorageIssue }) {
  const { t } = useTranslation();
  const text =
    issue.code === "unconfirmed"
      ? t("watchMode.issueUnconfirmed")
      : issue.code === "notMounted"
        ? t("watchMode.issueNotMounted", { path: issue.path })
        : t("watchMode.issueUnavailable", { path: issue.path, detail: issue.detail });
  return <span className="break-all text-fg-muted">{text}</span>;
}
