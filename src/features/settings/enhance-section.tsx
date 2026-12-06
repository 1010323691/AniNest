import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Download, RotateCcw, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/segmented";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { formatBytes } from "@/lib/format";
import { isMac } from "@/features/library/player-route";
import { ipc, type EnhanceStatus } from "@/services/ipc";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { InterpolationHeight, Settings, UpscaleSharpness } from "@/types/settings";
import type { useUpdateSettings } from "@/hooks/useSettings";
import { SettingRow, SettingsSection } from "./components";

type Patch = ReturnType<typeof useUpdateSettings>["patch"];

const ENHANCE_KEY = ["enhance-status"] as const;

/**
 * 画质增强：超分（FSR 着色器，随应用分发）与 2× 插帧（RIFE；Windows 与 macOS 15+ 的 Apple 芯片 Mac，组件首次开启时下载）。
 * 只在桌面版显示：开了任何一项就改用 mpv 独立窗口播放（播放页做不了），网页版没有 mpv。改动在下次打开播放器时生效。
 */
export function EnhanceSection({ s, patch }: { s: Settings; patch: Patch }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const { data: status } = useQuery<EnhanceStatus, AppError>({ queryKey: ENHANCE_KEY, queryFn: ipc.getEnhanceStatus });
  useTauriEvent("enhance-changed", () => void qc.invalidateQueries({ queryKey: ENHANCE_KEY }));
  const setStatus = (next: EnhanceStatus) => qc.setQueryData(ENHANCE_KEY, next);
  const fail = (e: AppError) => toast.error(t("common.errorTitle"), e.message);

  const install = () => ipc.installEnhanceRuntime().then(setStatus, fail);
  const remove = () => ipc.removeEnhanceRuntime().then(setStatus, fail);
  const p = s.player;
  const unsupported = status?.state === "unsupported";

  const toggleInterpolation = (on: boolean) => {
    void patch("player", { interpolation: on });
    // 第一次开启时顺手下载组件，省得用户再找按钮
    if (on && (status?.state === "missing" || status?.state === "failed")) void install();
  };

  return (
    <SettingsSection title={t("settings.enhance.title")}>
      <SettingRow label={t("settings.enhance.upscale")} hint={t("settings.enhance.upscaleHint")} htmlFor="upscale">
        <Switch id="upscale" checked={p.upscale} onCheckedChange={(v) => void patch("player", { upscale: v })} />
      </SettingRow>
      {p.upscale && (
        <SettingRow label={t("settings.enhance.sharpness")} hint={t("settings.enhance.sharpnessHint")}>
          <Segmented<UpscaleSharpness>
            aria-label={t("settings.enhance.sharpness")}
            value={p.upscaleSharpness}
            onChange={(v) => void patch("player", { upscaleSharpness: v })}
            options={[
              { value: "low", label: t("settings.enhance.sharpLow") },
              { value: "medium", label: t("settings.enhance.sharpMedium") },
              { value: "high", label: t("settings.enhance.sharpHigh") },
            ]}
          />
        </SettingRow>
      )}

      <SettingRow
        label={t("settings.enhance.interpolation")}
        hint={unsupported ? t("settings.enhance.unsupported") : t("settings.enhance.interpolationHint")}
        htmlFor="interpolation"
      >
        <Switch id="interpolation" disabled={unsupported} checked={p.interpolation && !unsupported} onCheckedChange={toggleInterpolation} />
      </SettingRow>
      {!unsupported && status && <RuntimeRow status={status} onInstall={install} onRemove={remove} />}
      {p.interpolation && !unsupported && (
        <>
          <SettingRow label={t("settings.enhance.height")} hint={t("settings.enhance.heightHint")}>
            <Select<InterpolationHeight>
              aria-label={t("settings.enhance.height")}
              value={p.interpolationHeight}
              onChange={(v) => void patch("player", { interpolationHeight: v })}
              options={[
                { value: "540", label: "540p" },
                { value: "720", label: t("settings.enhance.height720") },
                { value: "1080", label: "1080p" },
                { value: "source", label: t("settings.enhance.heightSource") },
              ]}
            />
          </SettingRow>
          <SettingRow label={t("settings.enhance.postprocess")} hint={t("settings.enhance.postprocessHint")} htmlFor="interp-enhance">
            <Switch id="interp-enhance" checked={p.interpolationEnhance} onCheckedChange={(v) => void patch("player", { interpolationEnhance: v })} />
          </SettingRow>
        </>
      )}
      <p className="px-5 py-3 text-xs leading-relaxed text-fg-subtle">
        {p.upscale && p.interpolation && !unsupported ? t("settings.enhance.bothNote") : t("settings.enhance.note")}
        <br />
        {t(isMac ? "settings.enhance.mpvNoteMac" : "settings.enhance.mpvNote")}
      </p>
    </SettingsSection>
  );
}

function RuntimeRow({ status, onInstall, onRemove }: { status: EnhanceStatus; onInstall: () => void; onRemove: () => void }) {
  const { t } = useTranslation();
  if (status.state === "installing") {
    const pct = status.total > 0 ? Math.min(100, Math.round((status.downloaded / status.total) * 100)) : 0;
    return (
      <SettingRow label={t("settings.enhance.runtime")} hint={t("settings.enhance.downloading", { done: formatBytes(status.downloaded), total: formatBytes(status.total) })}>
        <div className="h-1.5 w-32 overflow-hidden rounded-full bg-surface-3" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
          <div className="h-full bg-accent transition-[width]" style={{ width: `${pct}%` }} />
        </div>
      </SettingRow>
    );
  }
  if (status.state === "ready") {
    return (
      <SettingRow label={t("settings.enhance.runtime")} hint={t("settings.enhance.runtimeReady", { disk: formatBytes(status.disk) })}>
        <ConfirmDialog
          danger
          title={t("settings.enhance.removeTitle")}
          description={t("settings.enhance.removeDesc", { disk: formatBytes(status.disk) })}
          confirmLabel={t("settings.enhance.remove")}
          onConfirm={onRemove}
          trigger={
            <Button size="sm" variant="outline">
              <Trash2 />
              {t("settings.enhance.remove")}
            </Button>
          }
        />
      </SettingRow>
    );
  }
  if (status.state === "unsupported") return null;
  const failed = status.state === "failed";
  const hint =
    status.state === "missing"
      ? t("settings.enhance.runtimeMissing", { download: formatBytes(status.download), disk: formatBytes(status.disk) })
      : undefined;
  return (
    <SettingRow label={t("settings.enhance.runtime")} hint={hint} error={failed ? status.message : undefined}>
      <Button size="sm" variant="outline" onClick={onInstall}>
        {failed ? <RotateCcw /> : <Download />}
        {failed ? t("settings.enhance.retry") : t("settings.enhance.download")}
      </Button>
    </SettingRow>
  );
}
