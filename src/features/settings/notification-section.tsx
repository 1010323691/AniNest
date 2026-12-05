import { useState } from "react";
import { Send } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { ipc } from "@/services/ipc";
import { isTauri } from "@/services/runtime";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { NotificationChannel, NotificationSettings, Settings } from "@/types/settings";
import { CommitInput, SettingRow, SettingsSection } from "./components";

type Patch = <K extends keyof Settings>(section: K, values: Partial<Settings[K]>) => Promise<Settings | undefined>;
type Events = NotificationSettings["events"];

const EVENTS: (keyof Events)[] = ["libraryAdded", "downloadFailed", "diskLow", "episodeMissing", "updateAvailable"];

/** 文本字段：渠道对象整体提交（后端按字段合并到渠道），凭据显示为掩码，原样提交表示不变 */
interface Field<C extends NotificationChannel> {
  key: Exclude<keyof NotificationSettings[C], "enabled"> & string;
  placeholder?: string;
  secret?: boolean;
}

const FIELDS: { [C in Exclude<NotificationChannel, "system">]: Field<C>[] } = {
  telegram: [
    { key: "botToken", placeholder: "123456:ABC-DEF…", secret: true },
    { key: "chatId", placeholder: "123456789" },
    { key: "apiUrl", placeholder: "https://api.telegram.org" },
  ],
  bark: [
    { key: "serverUrl", placeholder: "https://api.day.app" },
    { key: "deviceKey", secret: true },
  ],
  ntfy: [
    { key: "serverUrl", placeholder: "https://ntfy.sh" },
    { key: "topic", placeholder: "aninest" },
    { key: "token", secret: true },
  ],
  serverChan: [{ key: "sendKey", placeholder: "SCT… / sctp…", secret: true }],
  webhook: [{ key: "url", placeholder: "https://", secret: true }],
};

function TestButton({ channel }: { channel: NotificationChannel }) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    try {
      await ipc.testNotification(channel);
      toast.success(t("settings.notification.testSent"));
    } catch (e) {
      toast.error(t("settings.notification.testFailed"), (e as AppError).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Button size="sm" variant="ghost" loading={busy} disabled={busy} onClick={() => void run()}>
      <Send />
      {t("settings.notification.test")}
    </Button>
  );
}

export function NotificationSection({ s, patch, fieldError }: { s: Settings; patch: Patch; fieldError: (field: string) => string | undefined }) {
  const { t } = useTranslation();
  const n = s.notification;
  const set = <C extends NotificationChannel>(channel: C, values: Partial<NotificationSettings[C]>) =>
    void patch("notification", { [channel]: { ...n[channel], ...values } } as Partial<NotificationSettings>);
  const channels = Object.keys(FIELDS) as Exclude<NotificationChannel, "system">[];

  return (
    <>
      <SettingsSection title={t("settings.sections.notification")}>
        {EVENTS.map((key) => (
          <SettingRow key={key} label={t(`settings.notification.events.${key}`)} hint={t(`settings.notification.events.${key}Hint`)} htmlFor={`notify-${key}`}>
            <Switch id={`notify-${key}`} checked={n.events[key]} onCheckedChange={(v) => void patch("notification", { events: { ...n.events, [key]: v } })} />
          </SettingRow>
        ))}
      </SettingsSection>

      <SettingsSection title={t("settings.sections.notificationChannels")}>
        {/* 系统通知只有桌面版有；服务端版没有通知中心 */}
        {isTauri && (
          <SettingRow label={t("settings.notification.channels.system")} hint={t("settings.notification.channels.systemHint")} htmlFor="notify-system">
            <TestButton channel="system" />
            <Switch id="notify-system" checked={n.system.enabled} onCheckedChange={(v) => set("system", { enabled: v })} />
          </SettingRow>
        )}
        {channels.map((channel) => {
          const cfg = n[channel] as unknown as Record<string, string | boolean>;
          const error = fieldError(`notification.${channel}`);
          return (
            <div key={channel}>
              <SettingRow label={t(`settings.notification.channels.${channel}`)} hint={t(`settings.notification.channels.${channel}Hint`)} error={cfg.enabled ? undefined : error} htmlFor={`notify-${channel}`}>
                {cfg.enabled && <TestButton channel={channel} />}
                <Switch id={`notify-${channel}`} checked={!!cfg.enabled} onCheckedChange={(v) => set(channel, { enabled: v } as Partial<NotificationSettings[typeof channel]>)} />
              </SettingRow>
              {cfg.enabled && (
                <div className="flex flex-col gap-3 border-t border-border bg-surface/40 px-5 py-3">
                  {(FIELDS[channel] as Field<typeof channel>[]).map((f) => (
                    <label key={f.key} className="flex flex-col gap-1.5">
                      <span className="text-[13px] text-fg-muted">{t(`settings.notification.fields.${channel}.${f.key}` as "settings.notification.fields.webhook.url")}</span>
                      <CommitInput
                        id={`notify-${channel}-${f.key}`}
                        type={f.secret ? "password" : "text"}
                        className="w-full font-mono"
                        placeholder={f.placeholder}
                        invalid={!!error}
                        value={String(cfg[f.key] ?? "")}
                        onCommit={(r) => set(channel, { [f.key]: r } as unknown as Partial<NotificationSettings[typeof channel]>)}
                      />
                    </label>
                  ))}
                  {error && <p className="text-xs text-danger">{error}</p>}
                </div>
              )}
            </div>
          );
        })}
      </SettingsSection>
    </>
  );
}
