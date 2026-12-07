import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { CheckCircle2, HardDrive, Loader2, Server, Wifi, XCircle } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { FieldMessage } from "@/components/ui/field-message";
import { LogoMark } from "@/components/logo";
import { WindowButtons } from "@/app/layout/title-bar";
import { ipc } from "@/services/ipc";
import { isTauri } from "@/services/runtime";
import { cn } from "@/lib/utils";
import type { AppError, RemoteConnectionTest } from "@/types/app";

/** 全新安装首次启动时的运行模式选择界面（不创建本地数据库，确认后再重启进入对应模式） */
export function ModeSetupPage() {
  const { t } = useTranslation();
  const [selected, setSelected] = useState<"local" | "remote">("local");
  const [name, setName] = useState("NAS");
  const [url, setUrl] = useState("");
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<RemoteConnectionTest | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string>();

  const runTest = async () => {
    if (!url.trim() || testing) return;
    setTesting(true);
    setError(undefined);
    setTestResult(null);
    try {
      const res = await ipc.testRemoteConnection(url.trim());
      setTestResult(res);
      if (!res.ok) setError(res.error ?? t("mode.testFailed"));
    } catch (e) {
      setError((e as AppError).message);
    } finally {
      setTesting(false);
    }
  };

  const confirm = async (e: FormEvent) => {
    e.preventDefault();
    if (submitting) return;
    setSubmitting(true);
    setError(undefined);
    try {
      if (selected === "local") {
        await ipc.switchRunMode("local");
        return;
      }
      const trimmedName = name.trim() || "NAS";
      const res = await ipc.testRemoteConnection(url.trim());
      setTestResult(res);
      if (!res.ok || !res.compatible) {
        setError(res.error ?? t("mode.testFailed"));
        setSubmitting(false);
        return;
      }
      const profile = await ipc.saveRemoteProfile({ name: trimmedName, url: res.url, setActive: true });
      await ipc.switchRunMode("remote", profile.id);
    } catch (err) {
      setError((err as AppError).message);
      setSubmitting(false);
    }
  };

  return (
    <div className="flex min-h-screen flex-col bg-surface">
      {isTauri && (
        <div data-tauri-drag-region className="flex h-10 shrink-0 items-center justify-end">
          <WindowButtons />
        </div>
      )}
      <div className="flex flex-1 items-center justify-center p-6">
        <form
          onSubmit={(e) => void confirm(e)}
          className="flex w-[min(560px,94vw)] flex-col rounded-2xl border border-border bg-surface-2 p-7 shadow-pop"
        >
          <div className="mb-2 flex items-center gap-2.5">
            <LogoMark className="size-8" />
            <h1 className="text-xl font-semibold">{t("mode.setupTitle")}</h1>
          </div>
          <p className="mb-5 text-[13px] leading-relaxed text-fg-muted">{t("mode.setupDesc")}</p>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <button
              type="button"
              onClick={() => {
                setSelected("local");
                setError(undefined);
              }}
              className={cn(
                "flex flex-col items-start gap-2 rounded-xl border p-4 text-left transition-colors",
                selected === "local"
                  ? "border-accent bg-accent/10"
                  : "border-border bg-surface hover:border-border-strong",
              )}
            >
              <HardDrive className={cn("size-5", selected === "local" ? "text-accent" : "text-fg-muted")} />
              <div className="text-[14px] font-semibold">{t("mode.localTitle")}</div>
              <p className="text-[12px] leading-relaxed text-fg-muted">{t("mode.localDesc")}</p>
            </button>

            <button
              type="button"
              onClick={() => {
                setSelected("remote");
                setError(undefined);
              }}
              className={cn(
                "flex flex-col items-start gap-2 rounded-xl border p-4 text-left transition-colors",
                selected === "remote"
                  ? "border-accent bg-accent/10"
                  : "border-border bg-surface hover:border-border-strong",
              )}
            >
              <Server className={cn("size-5", selected === "remote" ? "text-accent" : "text-fg-muted")} />
              <div className="text-[14px] font-semibold">{t("mode.remoteTitle")}</div>
              <p className="text-[12px] leading-relaxed text-fg-muted">{t("mode.remoteDesc")}</p>
            </button>
          </div>

          {selected === "remote" && (
            <div className="mt-5 flex flex-col gap-3 rounded-xl border border-border bg-surface p-4">
              <div>
                <label htmlFor="setup-remote-name" className="mb-1 block text-[12px] font-medium text-fg-muted">
                  {t("mode.profileName")}
                </label>
                <Input
                  id="setup-remote-name"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder="NAS"
                />
              </div>
              <div>
                <label htmlFor="setup-remote-url" className="mb-1 block text-[12px] font-medium text-fg-muted">
                  {t("mode.serverUrl")}
                </label>
                <div className="flex gap-2">
                  <Input
                    id="setup-remote-url"
                    value={url}
                    onChange={(e) => {
                      setUrl(e.target.value);
                      setTestResult(null);
                      setError(undefined);
                    }}
                    placeholder="http://192.168.1.10:8686"
                    className="flex-1"
                  />
                  <Button type="button" variant="ghost" onClick={() => void runTest()} disabled={!url.trim() || testing}>
                    {testing ? <Loader2 className="animate-spin" /> : <Wifi />}
                    {t("mode.testConnection")}
                  </Button>
                </div>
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
            </div>
          )}

          <FieldMessage className="mt-3" error={error} />

          <div className="mt-5 flex items-center justify-between gap-3">
            <p className="text-[12px] text-fg-subtle">{t("mode.switchLaterHint")}</p>
            <Button
              type="submit"
              variant="primary"
              loading={submitting}
              disabled={submitting || (selected === "remote" && !url.trim())}
            >
              {selected === "local" ? t("mode.enterLocal") : t("mode.enterRemote")}
            </Button>
          </div>
        </form>
      </div>
    </div>
  );
}
