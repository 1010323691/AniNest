import { isAndroid } from "@/services/runtime";
import { useEffect, useState } from "react";
import { Dialog } from "radix-ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { CheckCircle2, Loader2, RefreshCw, XCircle } from "lucide-react";
import { Button } from "@/components/ui/button";
import { chooseDirectory } from "@/components/directory-picker";
import { DirectoryField, NestedSections, SettingRow, SettingsSection } from "@/features/settings/components";
import { SitesSection } from "@/features/settings/settings-page";
import { useSettings, useUpdateSettings } from "@/hooks/useSettings";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import { cn } from "@/lib/utils";
import type { AppError, NetworkProbe } from "@/types/app";
import type { Settings } from "@/types/settings";

type Step = "mode" | "dirs" | "sites" | "network";

/**
 * 首次启动引导：运行模式 → 目录 → 资源站 → 网络检测（bgm.tv 连不上时推荐备用源）。
 * 选在线追番模式时跳过媒体库目录；资源站可以跳过，之后点播时再提示添加
 */
export function OnboardingDialog() {
  const qc = useQueryClient();
  const info = useQuery({ queryKey: queryKeys.appInfo, queryFn: ipc.getAppInfo, staleTime: Infinity }).data;
  const settings = useSettings().data;
  const [closed, setClosed] = useState(false);
  const finish = () => {
    setClosed(true);
    ipc
      .completeOnboarding()
      .then(() => qc.invalidateQueries({ queryKey: queryKeys.appInfo }))
      .catch((e: AppError) => console.warn("记录引导完成失败", e));
  };
  if (!info?.onboarding || !settings || closed) return null;
  return <Wizard settings={settings} onFinish={finish} />;
}

function Wizard({ settings: s, onFinish }: { settings: Settings; onFinish: () => void }) {
  const { t } = useTranslation();
  const { patch } = useUpdateSettings();
  const [step, setStep] = useState(0);
  // 旧版服务端没有业务模式：不显示模式这一步
  const hasMode = !isAndroid && s.general.watchMode !== undefined;
  const online = s.general.watchMode === "online";
  const steps: Step[] = [...(hasMode ? (["mode"] as const) : []), ...(online ? [] : (["dirs"] as const)), "sites", "network"];
  const current = steps[Math.min(step, steps.length - 1)] ?? "sites";
  const last = step >= steps.length - 1;
  const next = async () => {
    // 资源库模式：过了目录这一步即确认目录（建议路径也要能写入，失败时留在这一步）
    if (current === "dirs" && !s.storage.dirsConfirmed && s.storage.dirsConfirmed !== undefined) {
      if (!(await patch("storage", { dirsConfirmed: true }))) return;
    }
    if (last) onFinish();
    else setStep(step + 1);
  };

  const pickDir = async (key: "downloadDir" | "libraryDir", title: string) => {
    try {
      const dir = await chooseDirectory(title, s.storage[key]);
      if (dir) await patch("storage", { [key]: dir });
    } catch (e) {
      toast.error(t("common.errorTitle"), (e as AppError).message);
    }
  };

  return (
    <Dialog.Root open onOpenChange={(v) => !v && onFinish()}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <Dialog.Content
          aria-describedby={undefined}
          onInteractOutside={(e) => e.preventDefault()}
          // 手机：全屏分步页，让出顶部和底部安全区
          className="fixed top-1/2 left-1/2 z-50 flex max-h-[min(680px,90vh)] w-[min(620px,94vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in flex-col overflow-hidden rounded-2xl border border-border-strong bg-surface-2 shadow-pop mobile:inset-0 mobile:max-h-none mobile:w-full mobile:translate-x-0 mobile:translate-y-0 mobile:rounded-none mobile:border-0 mobile:pt-[env(safe-area-inset-top)] mobile:pb-[env(safe-area-inset-bottom)]"
        >
          <div className="shrink-0 px-6 pt-5 pb-3 mobile:px-4">
            <ol className="mb-3 flex gap-2" aria-label={t("onboarding.progress")}>
              {steps.map((k, i) => (
                <li key={k} className={cn("h-1 flex-1 rounded-full", i <= step ? "bg-accent" : "bg-surface-3")} />
              ))}
            </ol>
            <Dialog.Title className="text-lg font-semibold mobile:text-[22px] mobile:font-bold">{t(`onboarding.${current}.title`)}</Dialog.Title>
            <p className="mt-1 text-[13px] leading-relaxed text-fg-muted mobile:text-sm">{t(`onboarding.${current}.desc`)}</p>
          </div>

          <NestedSections.Provider value={true}>
          <div className="min-h-0 flex-1 overflow-y-auto px-6 py-2 mobile:px-3">
            {current === "mode" && <ModeStep settings={s} patch={patch} />}
            {current === "dirs" && (
              <SettingsSection title={t("settings.sections.storage")}>
                <SettingRow stacked label={t("settings.storage.libraryDir")} hint={t("settings.storage.libraryDirHint")} htmlFor="ob-library">
                  <DirectoryField id="ob-library" value={s.storage.libraryDir} onPick={() => void pickDir("libraryDir", t("settings.storage.pickTitleLibrary"))} />
                </SettingRow>
                <SettingRow stacked label={t("settings.storage.downloadDir")} hint={t("settings.storage.downloadDirHint")} htmlFor="ob-download">
                  <DirectoryField id="ob-download" value={s.storage.downloadDir} onPick={() => void pickDir("downloadDir", t("settings.storage.pickTitleDownload"))} />
                </SettingRow>
              </SettingsSection>
            )}
            {current === "sites" && <SitesSection settings={s} patch={patch} collapsible={false} />}
            {current === "network" && <NetworkStep settings={s} patch={patch} />}
          </div>
          </NestedSections.Provider>

          <div className="flex shrink-0 items-center gap-2 px-6 pt-3 pb-5 mobile:border-t mobile:border-border mobile:px-4 mobile:pb-3 mobile:[&>button]:h-12 mobile:[&>button]:text-base">
            <Button variant="ghost" className="mr-auto text-fg-subtle" onClick={onFinish}>
              {t("onboarding.skip")}
            </Button>
            {step > 0 && (
              <Button variant="ghost" onClick={() => setStep(step - 1)}>
                {t("common.back")}
              </Button>
            )}
            <Button variant="primary" onClick={() => void next()}>
              {last ? t("onboarding.finish") : t("onboarding.next")}
            </Button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

const MIRROR_LABEL = { off: "onboarding.network.official", bgmLat: "settings.advanced.mirrorBgmLat", anibt: "settings.advanced.mirrorAnibt" } as const satisfies Record<NetworkProbe["mirror"], string>;

function NetworkStep({ settings: s, patch }: { settings: Settings; patch: ReturnType<typeof useUpdateSettings>["patch"] }) {
  const { t } = useTranslation();
  const test = useMutation<NetworkProbe[], AppError>({ mutationFn: ipc.testNetwork });
  const { mutate } = test;
  // 进入这一步就检测一次
  useEffect(() => mutate(), [mutate]);
  const probes = test.data ?? [];
  const official = probes.find((p) => p.mirror === "off");
  // 官方连不上时推荐最快的可用备用源
  const best = probes.filter((p) => p.mirror !== "off" && p.ok).sort((a, b) => a.latencyMs - b.latencyMs)[0];
  const current = s.network.bangumiMirror;

  return (
    <div className="flex flex-col gap-4">
      <SettingsSection title={t("onboarding.network.results")}>
        {test.isPending && (
          <div className="flex min-h-14 items-center gap-2 px-5 text-[13px] text-fg-muted">
            <Loader2 className="size-4 animate-spin" />
            {t("onboarding.network.testing")}
          </div>
        )}
        {test.error && <div className="flex min-h-14 items-center px-5 text-[13px] text-danger">{test.error.message}</div>}
        {probes.map((p) => (
          <SettingRow key={p.mirror} label={t(MIRROR_LABEL[p.mirror])} hint={p.ok ? t("onboarding.network.latency", { ms: p.latencyMs }) : t("onboarding.network.failed")}>
            {p.ok ? <CheckCircle2 className="size-5 text-mint" aria-label="ok" /> : <XCircle className="size-5 text-danger" aria-label="failed" />}
          </SettingRow>
        ))}
      </SettingsSection>

      {official && !test.isPending && (
        <p className="px-1 text-[13px] leading-relaxed text-fg-muted">
          {official.ok
            ? t("onboarding.network.directOk")
            : best
              ? current === best.mirror
                ? t("onboarding.network.mirrorOn", { name: t(MIRROR_LABEL[best.mirror]) })
                : t("onboarding.network.recommend", { name: t(MIRROR_LABEL[best.mirror]) })
              : t("onboarding.network.allFailed")}
        </p>
      )}
      <div className="flex gap-2 px-1">
        {official && !official.ok && best && current !== best.mirror && (
          <Button size="sm" variant="primary" onClick={() => void patch("network", { bangumiMirror: best.mirror })}>
            {t("onboarding.network.useMirror", { name: t(MIRROR_LABEL[best.mirror]) })}
          </Button>
        )}
        <Button size="sm" variant="ghost" loading={test.isPending} disabled={test.isPending} onClick={() => mutate()}>
          <RefreshCw />
          {t("onboarding.network.retest")}
        </Button>
      </div>
    </div>
  );
}

function ModeStep({ settings: s, patch }: { settings: Settings; patch: ReturnType<typeof useUpdateSettings>["patch"] }) {
  const { t } = useTranslation();
  const mode = s.general.watchMode ?? "library";
  const option = (value: "library" | "online") => (
    <button
      type="button"
      role="radio"
      aria-checked={mode === value}
      onClick={() => void patch("general", { watchMode: value })}
      className={cn(
        "flex flex-col gap-1 rounded-xl border px-4 py-3 text-left transition-colors",
        mode === value ? "border-accent bg-accent-soft" : "border-border bg-surface-2 hover:bg-surface-3",
      )}
    >
      <span className="text-[15px] font-medium">{t(`watchMode.${value}`)}</span>
      <span className="text-[13px] leading-relaxed text-fg-muted">{t(value === "online" ? "onboarding.mode.onlineDesc" : "onboarding.mode.libraryDesc")}</span>
    </button>
  );
  return (
    <div role="radiogroup" aria-label={t("watchMode.mode")} className="flex flex-col gap-3 py-2">
      {option("library")}
      {option("online")}
    </div>
  );
}
