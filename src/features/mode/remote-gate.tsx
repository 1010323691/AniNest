import { useCallback, useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { HardDrive, Loader2, RefreshCw, ServerOff, Settings2, ShieldAlert } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { FieldMessage } from "@/components/ui/field-message";
import { LogoMark } from "@/components/logo";
import { WindowButtons } from "@/app/layout/title-bar";
import { AuthGate } from "@/features/auth/auth-gate";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { ipc, UNAUTHORIZED_EVENT } from "@/services/ipc";
import { queryClient } from "@/services/queryClient";
import { isTauri, setRuntimeContext, useRuntimeContext } from "@/services/runtime";
import type { AppError } from "@/types/app";

/**
 * 远程客户端模式门禁：
 * - 实时监听后端连接状态（`remote-connection-changed` / `remote-auth-required` / `remote-reconnected`）。
 * - 远程连接失败、超时、版本不兼容时显示明确的故障恢复页，绝不自动切换回本地模式。
 * - 已连通但需要认证时，复用 `AuthGate` 进行登录或首次设置密码。
 */
export function RemoteGate({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  const ctx = useRuntimeContext();
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(ctx.activeProfile?.name ?? "NAS");
  const [url, setUrl] = useState(ctx.activeProfile?.url ?? "");
  const [error, setError] = useState<string>();

  const refreshContext = useCallback(async () => {
    try {
      const next = await ipc.getRuntimeContext();
      setRuntimeContext(next);
    } catch {
      /* 忽略瞬时读取失败 */
    }
  }, []);

  useTauriEvent("remote-connection-changed", () => void refreshContext());
  useTauriEvent("remote-auth-required", () => {
    window.dispatchEvent(new Event(UNAUTHORIZED_EVENT));
    void refreshContext();
  });
  useTauriEvent("remote-reconnected", () => {
    void refreshContext();
    void queryClient.invalidateQueries();
  });

  // 挂载并注册事件监听后补拉一次最新状态，避免启动探测在监听注册前完成导致卡在「正在连接」
  useEffect(() => {
    void refreshContext();
  }, [refreshContext]);

  useEffect(() => {
    setName(ctx.activeProfile?.name ?? "NAS");
    setUrl(ctx.activeProfile?.url ?? "");
  }, [ctx.activeProfile?.id, ctx.activeProfile?.name, ctx.activeProfile?.url]);

  const reconnect = async () => {
    if (busy) return;
    setBusy(true);
    setError(undefined);
    try {
      const res = await ipc.remoteReconnect();
      await refreshContext();
      if (!res.ok) setError(res.error ?? t("mode.testFailed"));
      else void queryClient.invalidateQueries();
    } catch (e) {
      setError((e as AppError).message);
    } finally {
      setBusy(false);
    }
  };

  const saveAndReconnect = async () => {
    if (busy || !url.trim()) return;
    setBusy(true);
    setError(undefined);
    try {
      const test = await ipc.testRemoteConnection(url.trim(), ctx.activeProfile?.id);
      if (!test.ok || !test.compatible) {
        setError(test.error ?? t("mode.testFailed"));
        setBusy(false);
        return;
      }
      await ipc.saveRemoteProfile({
        id: ctx.activeProfile?.id ?? null,
        name: name.trim() || "NAS",
        url: test.url,
        setActive: true,
      });
      await refreshContext();
      setEditing(false);
      void queryClient.invalidateQueries();
    } catch (e) {
      setError((e as AppError).message);
    } finally {
      setBusy(false);
    }
  };

  const switchToLocal = async () => {
    if (busy) return;
    setBusy(true);
    try {
      await ipc.switchRunMode("local");
    } catch (e) {
      setError((e as AppError).message);
      setBusy(false);
    }
  };

  const conn = ctx.connectionState;
  if (!conn || conn.state === "connecting") {
    return (
      <div className="flex min-h-screen flex-col bg-surface">
        {isTauri && (
          <div data-tauri-drag-region className="flex h-10 shrink-0 items-center justify-end">
            <WindowButtons />
          </div>
        )}
        <div className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-fg-muted">
          <Loader2 className="size-6 animate-spin text-accent" />
          <p className="text-[13px]">
            {t("mode.connectingTo", { target: ctx.activeProfile?.url ?? "" })}
          </p>
        </div>
      </div>
    );
  }

  if (conn.state === "connected" || conn.state === "authRequired" || conn.state === "setupRequired") {
    const authHeader = isTauri ? (
      <div data-tauri-drag-region className="flex h-10 shrink-0 items-center justify-end">
        <WindowButtons />
      </div>
    ) : undefined;
    const authFooter = (
      <div className="flex w-[min(380px,92vw)] flex-col gap-3">
        {editing && (
          <div className="flex flex-col gap-2.5 rounded-xl border border-border bg-surface-2 p-3.5 shadow-pop">
            <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="NAS" />
            <Input
              value={url}
              onChange={(e) => {
                setUrl(e.target.value);
                setError(undefined);
              }}
              placeholder="http://192.168.1.10:8686"
            />
            <FieldMessage error={error} />
            <div className="flex justify-end gap-2">
              <Button variant="ghost" size="sm" onClick={() => setEditing(false)}>
                {t("common.cancel")}
              </Button>
              <Button variant="primary" size="sm" loading={busy} onClick={() => void saveAndReconnect()}>
                {t("mode.saveAndConnect")}
              </Button>
            </div>
          </div>
        )}
        <div className="flex flex-wrap items-center justify-between gap-2 px-1 text-[12px] text-fg-muted">
          {ctx.activeProfile && (
            <span className="truncate" title={ctx.activeProfile.url}>
              {ctx.activeProfile.name} · {ctx.activeProfile.url}
            </span>
          )}
          <div className="ml-auto flex items-center gap-1.5">
            <Button variant="ghost" size="sm" onClick={() => setEditing((v) => !v)}>
              <Settings2 />
              {t("mode.editConnection")}
            </Button>
            <Button variant="ghost" size="sm" onClick={() => void switchToLocal()} disabled={busy}>
              <HardDrive />
              {t("mode.switchToLocal")}
            </Button>
          </div>
        </div>
      </div>
    );
    return (
      <AuthGate
        key={`${ctx.activeProfile?.id ?? ""}:${ctx.activeProfile?.url ?? ""}`}
        header={authHeader}
        footer={authFooter}
      >
        {children}
      </AuthGate>
    );
  }

  const isIncompatible = conn.state === "incompatible";
  const reason =
    conn.state === "error"
      ? conn.message
      : conn.state === "incompatible"
        ? conn.message
        : t("mode.noActiveProfile");

  return (
    <div className="flex min-h-screen flex-col bg-surface">
      {isTauri && (
        <div data-tauri-drag-region className="flex h-10 shrink-0 items-center justify-end">
          <WindowButtons />
        </div>
      )}
      <div className="flex flex-1 items-center justify-center p-6">
        <div className="flex w-[min(460px,94vw)] flex-col rounded-2xl border border-border bg-surface-2 p-6 shadow-pop">
          <div className="mb-3 flex items-center gap-2.5">
            <LogoMark className="size-7" />
            <h1 className="text-lg font-semibold">
              {isIncompatible ? t("mode.incompatibleTitle") : t("mode.unreachableTitle")}
            </h1>
          </div>

          <div className="mb-4 flex items-start gap-2.5 rounded-xl border border-danger/30 bg-danger/10 p-3.5 text-[13px] text-danger">
            {isIncompatible ? <ShieldAlert className="mt-0.5 size-4 shrink-0" /> : <ServerOff className="mt-0.5 size-4 shrink-0" />}
            <div className="min-w-0 flex-1 break-words">
              {ctx.activeProfile && (
                <div className="mb-1 text-[12px] text-fg-muted">
                  {ctx.activeProfile.name} · {ctx.activeProfile.url}
                </div>
              )}
              <div>{reason}</div>
            </div>
          </div>

          <p className="mb-4 text-[12px] leading-relaxed text-fg-subtle">{t("mode.noAutoFallbackHint")}</p>

          {editing && (
            <div className="mb-4 flex flex-col gap-2.5 rounded-xl border border-border bg-surface p-3.5">
              <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="NAS" />
              <Input
                value={url}
                onChange={(e) => {
                  setUrl(e.target.value);
                  setError(undefined);
                }}
                placeholder="http://192.168.1.10:8686"
              />
              <FieldMessage error={error} />
              <div className="flex justify-end gap-2">
                <Button variant="ghost" size="sm" onClick={() => setEditing(false)}>
                  {t("common.cancel")}
                </Button>
                <Button variant="primary" size="sm" loading={busy} onClick={() => void saveAndReconnect()}>
                  {t("mode.saveAndConnect")}
                </Button>
              </div>
            </div>
          )}

          {!editing && <FieldMessage className="mb-3" error={error} />}

          <div className="flex flex-wrap items-center gap-2">
            {ctx.activeProfile && !editing && (
              <Button variant="primary" loading={busy} onClick={() => void reconnect()}>
                <RefreshCw />
                {t("mode.reconnect")}
              </Button>
            )}
            <Button variant="ghost" onClick={() => setEditing((v) => !v)}>
              <Settings2 />
              {t("mode.editConnection")}
            </Button>
            <Button variant="ghost" className="ml-auto" onClick={() => void switchToLocal()} disabled={busy}>
              <HardDrive />
              {t("mode.switchToLocal")}
            </Button>
          </div>
        </div>
      </div>
    </div>
  );
}
