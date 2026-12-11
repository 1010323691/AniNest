import { useEffect, useRef, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Download, FileText, KeyRound, LogOut, Upload } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { auth, ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { isTauri } from "@/services/runtime";
import { toast } from "@/stores/toast";
import type { AppError, AuthStatus, ImportReport } from "@/types/app";
import { SettingRow, SettingsSection } from "./components";

const stamp = () => new Date().toISOString().slice(0, 10);

/** 网页版：把文本作为文件下载 */
function download(name: string, text: string, type: string) {
  const url = URL.createObjectURL(new Blob([text], { type }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/** 数据与诊断：导出 / 导入（设置、订阅、观看进度）、追番列表与诊断信息；`children` 接在诊断信息之后（日志级别等） */
export function DataSection({ children }: { children?: ReactNode }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const file = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState<"export" | "import" | "diagnostics" | null>(null);

  const run = async (kind: "export" | "import" | "diagnostics", job: () => Promise<void>) => {
    setBusy(kind);
    try {
      await job();
    } catch (e) {
      toast.error(t("common.errorTitle"), (e as AppError).message);
    } finally {
      setBusy(null);
    }
  };

  const imported = (r: ImportReport | null) => {
    if (!r) return;
    void qc.invalidateQueries();
    toast.success(t("settings.data.imported"), t("settings.data.importReport", { added: r.subscriptionsAdded, skipped: r.subscriptionsSkipped, playback: r.playbackRestored + (r.episodesRestored ?? 0) }));
  };

  const exportData = () =>
    run("export", async () => {
      const name = `aninest-export-${stamp()}.json`;
      if (isTauri) {
        const path = await ipc.saveExport("data", t("settings.data.export"), name);
        if (path) toast.success(t("settings.data.saved"), path);
      } else {
        download(name, JSON.stringify(await ipc.exportData(), null, 2), "application/json");
      }
    });

  const diagnostics = () =>
    run("diagnostics", async () => {
      const name = `aninest-diagnostics-${stamp()}.txt`;
      if (isTauri) {
        const path = await ipc.saveExport("diagnostics", t("settings.data.diagnostics"), name);
        if (path) toast.success(t("settings.data.saved"), path);
      } else {
        download(name, await ipc.getDiagnostics(), "text/plain");
      }
    });

  const importData = () => {
    if (isTauri) return void run("import", async () => imported(await ipc.openImport(t("settings.data.import"))));
    file.current?.click();
  };

  const onFile = (f: File | undefined) => {
    if (!f) return;
    void run("import", async () => {
      let data: unknown;
      try {
        data = JSON.parse(await f.text());
      } catch {
        throw { code: "validation", message: t("errors.importInvalid"), field: null } satisfies AppError;
      }
      imported(await ipc.importData(data));
    });
  };

  return (
    <SettingsSection id="settings-adv-data" title={t("settings.data.title")}>
      <SettingRow label={t("settings.data.backup")} hint={t("settings.data.backupHint")}>
        <Button size="sm" variant="outline" loading={busy === "export"} disabled={!!busy} onClick={() => void exportData()}>
          <Download />
          {t("settings.data.export")}
        </Button>
        <Button size="sm" variant="outline" loading={busy === "import"} disabled={!!busy} onClick={importData}>
          <Upload />
          {t("settings.data.import")}
        </Button>
        <input ref={file} type="file" accept="application/json,.json" className="hidden" onChange={(e) => {
          onFile(e.target.files?.[0]);
          e.target.value = "";
        }} />
      </SettingRow>
      <SubscriptionListRow />
      <SettingRow label={t("settings.data.diagnostics")} hint={t("settings.data.diagnosticsHint")}>
        <Button size="sm" variant="outline" loading={busy === "diagnostics"} disabled={!!busy} onClick={() => void diagnostics()}>
          <FileText />
          {t("settings.data.diagnosticsExport")}
        </Button>
      </SettingRow>
      {children}
    </SettingsSection>
  );
}

/** 只导出 / 导入追番列表（JSON），方便分享或在别的设备上快速追同一批番；原来放在追番页，合并成「我的番剧」后移到这里 */
function SubscriptionListRow() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState<"export" | "import" | null>(null);

  const exportAll = async () => {
    setBusy("export");
    try {
      const data = await ipc.exportSubscriptions();
      const list = (data as { subscriptions?: unknown[] } | null)?.subscriptions;
      const count = Array.isArray(list) ? list.length : 0;
      const name = `aninest-subscriptions-${stamp()}.json`;
      if (await ipc.saveTextFile(t("subscription.export"), name, JSON.stringify(data, null, 2))) toast.success(t("subscription.exported", { count }));
    } catch (e) {
      toast.error(t("subscription.exportFailed"), (e as AppError).message);
    } finally {
      setBusy(null);
    }
  };

  const importFile = async (f: File) => {
    setBusy("import");
    try {
      let data: unknown;
      try {
        data = JSON.parse(await f.text());
      } catch {
        throw { message: t("subscription.importInvalid") };
      }
      const report = await ipc.importSubscriptions(data);
      void qc.invalidateQueries({ queryKey: queryKeys.subscriptions });
      const summary = t("subscription.importedDesc", { added: report.added, skipped: report.skipped, failed: report.failed.length });
      if (report.failed.length) toast.error(t("subscription.imported"), `${summary}\n${report.failed.slice(0, 5).join("\n")}`);
      else toast.success(t("subscription.imported"), summary);
    } catch (e) {
      toast.error(t("subscription.importFailed"), (e as AppError).message);
    } finally {
      setBusy(null);
    }
  };

  return (
    <SettingRow label={t("settings.data.subscriptions")} hint={t("settings.data.subscriptionsHint")}>
      <Button size="sm" variant="outline" loading={busy === "export"} disabled={!!busy} onClick={() => void exportAll()}>
        <Download />
        {t("subscription.export")}
      </Button>
      <Button size="sm" variant="outline" loading={busy === "import"} disabled={!!busy} onClick={() => input.current?.click()}>
        <Upload />
        {t("subscription.import")}
      </Button>
      <input
        ref={input}
        type="file"
        accept="application/json,.json"
        className="hidden"
        onChange={(e) => {
          const f = e.target.files?.[0];
          e.target.value = "";
          if (f) void importFile(f);
        }}
      />
    </SettingRow>
  );
}

/** 网页版：访问密码（修改、退出登录） */
export function SecuritySection() {
  const { t } = useTranslation();
  const [status, setStatus] = useState<AuthStatus | null>(null);
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    auth.status().then(setStatus, () => setStatus(null));
  }, []);
  if (!status || status.mode === "off") return null;

  const change = async () => {
    if (next.length < status.minLength) return setError(t("errors.authTooShort", { min: status.minLength }));
    setBusy(true);
    setError(undefined);
    try {
      await auth.changePassword(current, next);
      setCurrent("");
      setNext("");
      toast.success(t("settings.security.changed"));
    } catch (e) {
      setError((e as AppError).message);
    } finally {
      setBusy(false);
    }
  };

  const logout = async () => {
    setBusy(true);
    try {
      await auth.logout();
      if (!isTauri) window.location.reload();
    } catch (e) {
      toast.error(t("settings.security.logoutFailed"), (e as AppError).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <SettingsSection title={t("settings.security.title")}>
      <SettingRow stacked label={t("settings.security.change")} hint={t("settings.security.changeHint")} error={error} htmlFor="pw-current">
        <div className="flex w-full flex-wrap items-center gap-2">
          <Input id="pw-current" type="password" autoComplete="current-password" className="min-w-0 flex-1" placeholder={t("settings.security.current")} value={current} invalid={!!error} onChange={(e) => { setCurrent(e.target.value); setError(undefined); }} />
          <Input type="password" autoComplete="new-password" aria-label={t("settings.security.new")} className="min-w-0 flex-1" placeholder={t("settings.security.new")} value={next} invalid={!!error} onChange={(e) => { setNext(e.target.value); setError(undefined); }} />
          <Button size="sm" className="mobile:h-11 mobile:w-full" loading={busy} disabled={busy || !current || !next} onClick={() => void change()}>
            <KeyRound />
            {t("settings.security.save")}
          </Button>
        </div>
      </SettingRow>
      <SettingRow label={t("settings.security.logout")} hint={t(isTauri ? "settings.security.logoutDesktopHint" : "settings.security.logoutHint")}>
        <Button size="sm" variant="outline" disabled={busy} onClick={() => void logout()}>
          <LogOut />
          {t("settings.security.logout")}
        </Button>
      </SettingRow>
    </SettingsSection>
  );
}
