import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { CheckCircle2, HardDrive, Loader2, Plus, RefreshCw, Server, Trash2, Wifi, XCircle } from "lucide-react";
import { AlertDialog } from "radix-ui";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { FieldMessage } from "@/components/ui/field-message";
import { SettingRow, SettingsSection } from "@/features/settings/components";
import { ipc } from "@/services/ipc";
import { setRuntimeContext, useRuntimeContext } from "@/services/runtime";
import { toast } from "@/stores/toast";
import { cn } from "@/lib/utils";
import type { AppError, ModeSwitchReadiness, RemoteConnectionTest, RemoteProfile, RunMode, UpdateInfo } from "@/types/app";

/** 设置页「运行模式与远程连接」分区（仅桌面版显示） */
export function ModeSection() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const ctx = useRuntimeContext();
  const boot = useQuery({ queryKey: ["bootstrap-config"], queryFn: ipc.getBootstrapConfig, staleTime: 5_000 });

  const [editing, setEditing] = useState<{ id: string | null; name: string; url: string } | null>(null);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<RemoteConnectionTest | null>(null);
  const [formError, setFormError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [pendingSwitch, setPendingSwitch] = useState<{
    target: RunMode;
    profileId?: string;
    readiness: ModeSwitchReadiness;
  } | null>(null);
  const [serverUpdate, setServerUpdate] = useState<UpdateInfo | null>(null);
  const [checkingServerUpdate, setCheckingServerUpdate] = useState(false);
  const [installingServerUpdate, setInstallingServerUpdate] = useState(false);

  useEffect(() => {
    setServerUpdate(null);
  }, [ctx.activeProfile?.id, ctx.serverVersion]);

  const checkServerUpdate = async () => {
    if (checkingServerUpdate || installingServerUpdate) return;
    setCheckingServerUpdate(true);
    try {
      const info = await ipc.remoteCheckServerUpdate();
      setServerUpdate(info);
      if (!info) toast.success(t("mode.serverUpToDate"), ctx.serverVersion ? `v${ctx.serverVersion}` : undefined);
    } catch (e) {
      toast.error(t("updater.checkFailed"), (e as AppError).message);
    } finally {
      setCheckingServerUpdate(false);
    }
  };

  const installServerUpdate = async () => {
    if (!serverUpdate || installingServerUpdate) return;
    if (!serverUpdate.canInstall) {
      toast.info(t("mode.serverManualUpdateTitle"), t("mode.serverManualUpdateHint"));
      return;
    }
    setInstallingServerUpdate(true);
    try {
      await ipc.remoteInstallServerUpdate();
      toast.success(t("mode.serverUpdatingTitle"), t("mode.serverUpdatingHint", { version: serverUpdate.version }));
      setServerUpdate(null);
    } catch (e) {
      toast.error(t("common.errorTitle"), (e as AppError).message);
    } finally {
      setInstallingServerUpdate(false);
    }
  };

  const isRemote = ctx.mode === "remote";
  const profiles = boot.data?.profiles ?? [];

  const refreshAll = async () => {
    await qc.invalidateQueries({ queryKey: ["bootstrap-config"] });
    const next = await ipc.getRuntimeContext().catch(() => null);
    if (next) setRuntimeContext(next);
  };

  const runTest = async (url: string, profileId?: string | null) => {
    setTesting(true);
    setFormError(undefined);
    setTestResult(null);
    try {
      const res = await ipc.testRemoteConnection(url, profileId);
      setTestResult(res);
      if (!res.ok) setFormError(res.error ?? t("mode.testFailed"));
    } catch (e) {
      setFormError((e as AppError).message);
    } finally {
      setTesting(false);
    }
  };

  const saveProfile = async () => {
    if (!editing || !editing.url.trim()) return;
    setBusy(true);
    setFormError(undefined);
    try {
      await ipc.saveRemoteProfile({
        id: editing.id,
        name: editing.name.trim() || "NAS",
        url: editing.url.trim(),
        setActive: profiles.length === 0,
      });
      setEditing(null);
      setTestResult(null);
      await refreshAll();
      toast.success(t("mode.profileSaved"));
    } catch (e) {
      setFormError((e as AppError).message);
    } finally {
      setBusy(false);
    }
  };

  const removeProfile = async (p: RemoteProfile) => {
    try {
      await ipc.deleteRemoteProfile(p.id);
      await refreshAll();
      toast.success(t("mode.profileDeleted"));
    } catch (e) {
      toast.error(t("common.errorTitle"), (e as AppError).message);
    }
  };

  const selectProfile = async (p: RemoteProfile) => {
    try {
      await ipc.selectRemoteProfile(p.id);
      await refreshAll();
      if (isRemote) {
        void qc.invalidateQueries();
      }
    } catch (e) {
      toast.error(t("common.errorTitle"), (e as AppError).message);
    }
  };

  const requestSwitch = async (target: RunMode, profileId?: string) => {
    if (target === "remote" && !profileId && !boot.data?.activeProfileId) {
      toast.error(t("common.errorTitle"), t("mode.needProfileFirst"));
      return;
    }
    try {
      const readiness = await ipc.checkModeSwitchReadiness();
      setPendingSwitch({ target, profileId, readiness });
    } catch (e) {
      toast.error(t("common.errorTitle"), (e as AppError).message);
    }
  };

  const confirmSwitch = async () => {
    if (!pendingSwitch) return;
    setBusy(true);
    try {
      await ipc.switchRunMode(pendingSwitch.target, pendingSwitch.profileId ?? boot.data?.activeProfileId);
    } catch (e) {
      toast.error(t("common.errorTitle"), (e as AppError).message);
      setBusy(false);
      setPendingSwitch(null);
    }
  };

  const conn = ctx.connectionState;

  return (
    <SettingsSection id="settings-mode" title={t("mode.sectionTitle")}>
      <SettingRow
        label={t("mode.currentMode")}
        hint={isRemote ? t("mode.currentRemoteHint") : t("mode.currentLocalHint")}
      >
        <div className="flex items-center gap-2">
          <span className="inline-flex items-center gap-1.5 rounded-full bg-surface-3 px-3 py-1 text-[12px] font-medium">
            {isRemote ? <Server className="size-3.5 text-accent" /> : <HardDrive className="size-3.5 text-accent" />}
            {isRemote ? t("mode.remoteTitle") : t("mode.localTitle")}
          </span>
          {isRemote ? (
            <Button size="sm" variant="ghost" onClick={() => void requestSwitch("local")}>
              {t("mode.switchToLocal")}
            </Button>
          ) : (
            <Button
              size="sm"
              variant="primary"
              disabled={profiles.length === 0}
              onClick={() => void requestSwitch("remote")}
            >
              {t("mode.switchToRemote")}
            </Button>
          )}
        </div>
      </SettingRow>

      {isRemote && ctx.activeProfile && (
        <>
          <SettingRow
            label={t("mode.connectionStatus")}
            hint={`${ctx.activeProfile.name} · ${ctx.activeProfile.url}${ctx.serverVersion ? ` · v${ctx.serverVersion}` : ""}`}
          >
            <div className="flex items-center gap-2">
              <span
                className={cn(
                  "text-[12px] font-medium",
                  conn?.state === "connected" ? "text-mint" : "text-warning",
                )}
              >
                {conn?.state === "connected" ? t("mode.statusConnected") : t("mode.statusAttention")}
              </span>
              <Button
                size="sm"
                variant="ghost"
                onClick={async () => {
                  await ipc.remoteReconnect().catch((e: AppError) => toast.error(t("common.errorTitle"), e.message));
                  await refreshAll();
                }}
              >
                <RefreshCw />
                {t("mode.reconnect")}
              </Button>
            </div>
          </SettingRow>

          {conn?.state === "connected" && (
            <SettingRow
              label={t("mode.serverVersion")}
              hint={
                serverUpdate
                  ? t("mode.serverUpdateAvailable", { version: serverUpdate.version })
                  : ctx.serverVersion
                    ? t("mode.serverVersionHint", { version: ctx.serverVersion })
                    : t("mode.serverVersionUnknown")
              }
            >
              <div className="flex items-center gap-2">
                {serverUpdate ? (
                  <Button
                    size="sm"
                    variant="primary"
                    loading={installingServerUpdate}
                    onClick={() => void installServerUpdate()}
                  >
                    {serverUpdate.canInstall
                      ? t("mode.updateServerNow", { version: serverUpdate.version })
                      : t("mode.serverManualUpdateAction")}
                  </Button>
                ) : (
                  <Button
                    size="sm"
                    variant="outline"
                    loading={checkingServerUpdate}
                    onClick={() => void checkServerUpdate()}
                  >
                    {t("mode.checkServerUpdate")}
                  </Button>
                )}
              </div>
            </SettingRow>
          )}
        </>
      )}

      <div className="flex flex-col gap-3 px-5 py-4">
        <div className="flex items-center justify-between">
          <div>
            <div className="text-[13px] font-medium">{t("mode.profilesTitle")}</div>
            <div className="text-[12px] text-fg-subtle">{t("mode.profilesHint")}</div>
          </div>
          {!editing && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                setEditing({ id: null, name: "", url: "" });
                setTestResult(null);
                setFormError(undefined);
              }}
            >
              <Plus />
              {t("mode.addProfile")}
            </Button>
          )}
        </div>

        {profiles.length > 0 && (
          <div className="flex flex-col gap-2">
            {profiles.map((p) => {
              const active = boot.data?.activeProfileId === p.id;
              return (
                <div
                  key={p.id}
                  className={cn(
                    "flex flex-wrap items-center justify-between gap-2 rounded-xl border px-3.5 py-2.5",
                    active ? "border-accent/60 bg-accent/5" : "border-border bg-surface",
                  )}
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2 text-[13px] font-medium">
                      <span className="truncate">{p.name}</span>
                      {active && (
                        <span className="rounded-full bg-accent/15 px-2 py-0.5 text-[11px] text-accent">
                          {t("mode.activeProfile")}
                        </span>
                      )}
                    </div>
                    <div className="truncate text-[12px] text-fg-muted">{p.url}</div>
                  </div>
                  <div className="flex items-center gap-1">
                    {!active && (
                      <Button size="sm" variant="ghost" onClick={() => void selectProfile(p)}>
                        {t("mode.useProfile")}
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => {
                        setEditing({ id: p.id, name: p.name, url: p.url });
                        setTestResult(null);
                        setFormError(undefined);
                      }}
                    >
                      {t("common.edit")}
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => void removeProfile(p)} aria-label={t("common.delete")}>
                      <Trash2 className="size-4 text-danger" />
                    </Button>
                  </div>
                </div>
              );
            })}
          </div>
        )}

        {editing && (
          <div className="flex flex-col gap-2.5 rounded-xl border border-border bg-surface p-3.5">
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              <Input
                value={editing.name}
                onChange={(e) => setEditing({ ...editing, name: e.target.value })}
                placeholder={t("mode.profileNamePlaceholder")}
              />
              <Input
                value={editing.url}
                onChange={(e) => {
                  setEditing({ ...editing, url: e.target.value });
                  setTestResult(null);
                  setFormError(undefined);
                }}
                placeholder="http://192.168.1.10:8686"
              />
            </div>

            {testResult && (
              <div
                className={cn(
                  "flex items-center gap-2 rounded-lg px-3 py-2 text-[12px]",
                  testResult.ok ? "bg-mint/10 text-mint" : "bg-danger/10 text-danger",
                )}
              >
                {testResult.ok ? <CheckCircle2 className="size-4 shrink-0" /> : <XCircle className="size-4 shrink-0" />}
                <span>
                  {testResult.ok
                    ? t("mode.testSuccess", {
                        version: testResult.serverVersion ?? "unknown",
                        ms: testResult.latencyMs,
                      })
                    : (testResult.error ?? t("mode.testFailed"))}
                </span>
              </div>
            )}

            <FieldMessage error={formError} />

            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                variant="ghost"
                disabled={!editing.url.trim() || testing}
                onClick={() => void runTest(editing.url, editing.id)}
              >
                {testing ? <Loader2 className="animate-spin" /> : <Wifi />}
                {t("mode.testConnection")}
              </Button>
              <div className="ml-auto flex gap-2">
                <Button size="sm" variant="ghost" onClick={() => setEditing(null)}>
                  {t("common.cancel")}
                </Button>
                <Button size="sm" variant="primary" loading={busy} disabled={!editing.url.trim()} onClick={() => void saveProfile()}>
                  {t("common.save")}
                </Button>
              </div>
            </div>
          </div>
        )}
      </div>

      <AlertDialog.Root open={pendingSwitch != null} onOpenChange={(open) => !open && setPendingSwitch(null)}>
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
          <AlertDialog.Content className="fixed top-1/2 left-1/2 z-50 w-[min(420px,90vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop">
            <AlertDialog.Title className="text-base font-semibold">
              {pendingSwitch?.target === "remote" ? t("mode.confirmToRemoteTitle") : t("mode.confirmToLocalTitle")}
            </AlertDialog.Title>
            <AlertDialog.Description className="mt-2 whitespace-pre-line text-[13px] text-fg-muted">
              {pendingSwitch ? [...pendingSwitch.readiness.warnings, t("mode.switchRestartDesc")].join("\n") : ""}
            </AlertDialog.Description>
            <div className="mt-6 flex justify-end gap-2">
              <AlertDialog.Cancel asChild>
                <Button variant="ghost">{t("common.cancel")}</Button>
              </AlertDialog.Cancel>
              <AlertDialog.Action asChild>
                <Button variant="primary" loading={busy} onClick={() => void confirmSwitch()}>
                  {t("mode.confirmSwitch")}
                </Button>
              </AlertDialog.Action>
            </div>
          </AlertDialog.Content>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </SettingsSection>
  );
}
