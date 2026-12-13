import { useEffect } from "react";
import { Dialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import { Download, Sparkles } from "lucide-react";
import { cn } from "@/lib/utils";
import { sheetOnMobile } from "@/lib/mobile";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { Illustration } from "@/components/illustration";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { isAndroid, isWeb } from "@/services/runtime";
import type { UpdateProgress } from "@/types/app";
import { useUpdateStore } from "./update-store";

/** 启动后稍等再检查，不和首屏加载抢网络 */
const FIRST_CHECK_DELAY = 15_000;
/** 常驻托盘时每 6 小时再查一次 */
const CHECK_INTERVAL = 6 * 60 * 60 * 1000;

const DOTS = ["bg-sakura", "bg-mint", "bg-sky", "bg-apricot"];

const formatMb = (bytes: number) => (bytes / 1024 / 1024).toFixed(1);

/** 网页版没有更新器时手动更新的命令 */
const MANUAL_COMMAND = "docker compose pull && docker compose up -d";

/**
 * 发现新版本时的弹窗：展示更新说明，用户确认后才更新。
 * 桌面版下载、校验签名并安装，完成后应用自动重启；网页版（Docker）由更新器拉取新镜像重建容器，服务恢复后页面自动刷新。
 */
export function UpdateDialog() {
  const { t, i18n } = useTranslation();
  const { info, open, phase, progress, error, check, install, setProgress, close, skip } = useUpdateStore();

  useEffect(() => {
    const first = window.setTimeout(() => void check(false), FIRST_CHECK_DELAY);
    const timer = window.setInterval(() => void check(false), CHECK_INTERVAL);
    // Android 只在前台检查：回到前台时补上错过的检查
    const onVisible = () => {
      if (isAndroid && document.visibilityState === "visible" && Date.now() - useUpdateStore.getState().checkedAt > CHECK_INTERVAL) void check(false);
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      window.clearTimeout(first);
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [check]);

  useTauriEvent<UpdateProgress>("update-progress", (p) => {
    if (p) setProgress(p);
  });

  if (!info) return null;
  const lang = i18n.language === "en-US" ? "en-US" : "zh-CN";
  const notes = info.notesI18n?.[lang] ?? info.notesI18n?.["zh-CN"] ?? (info.notes ? info.notes.split(/\r?\n/).map((s) => s.replace(/^[-*•]\s*/, "").trim()).filter(Boolean) : []);
  const busy = phase === "downloading" || phase === "installing";
  // 网页版没有配置更新器：只能提示手动更新
  const manual = isWeb && !info.canInstall;
  const ratio = progress?.total ? progress.downloaded / progress.total : 0;

  return (
    <Dialog.Root open={open} onOpenChange={(v) => !v && close()}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <Dialog.Content
          aria-describedby={undefined}
          onOpenAutoFocus={(e) => e.preventDefault()}
          // 下载安装过程中不允许点遮罩或按 Esc 关掉
          onInteractOutside={(e) => busy && e.preventDefault()}
          onEscapeKeyDown={(e) => busy && e.preventDefault()}
          className={cn("fixed top-1/2 left-1/2 z-50 flex max-h-[min(600px,88vh)] w-[min(440px,92vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in flex-col overflow-hidden rounded-2xl border border-border-strong bg-surface-2 shadow-pop", sheetOnMobile)}
        >
          <div className="relative flex shrink-0 flex-col items-center bg-[linear-gradient(160deg,var(--mint-soft),var(--sky-soft)_70%,transparent)] px-6 pt-6 pb-4 text-center">
            <Sparkles aria-hidden className="absolute top-5 left-7 size-4 text-apricot" strokeWidth={1.75} />
            <Illustration name="download" className="size-24" />
            <span className="mt-1 rounded-full bg-surface-2/80 px-2.5 py-0.5 text-[12px] font-medium text-accent tabular-nums">
              v{info.currentVersion} → v{info.version}
            </span>
            <Dialog.Title className="mt-2 text-lg font-semibold">{t("updater.title")}</Dialog.Title>
            <p className="mt-1 text-[13px] text-fg-muted">{t("updater.subtitle")}</p>
          </div>

          {notes.length > 0 && (
            <div className="min-h-0 flex-1 overflow-y-auto px-6 py-3 mobile:px-4">
              <ul className="space-y-2">
                {notes.map((note, i) => (
                  <li key={i} className="flex gap-2.5 text-[13px] leading-relaxed mobile:text-sm">
                    <span aria-hidden className={`mt-[7px] size-1.5 shrink-0 rounded-full ${DOTS[i % DOTS.length]}`} />
                    <span>{note}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}

          <div className="shrink-0 px-6 pt-2 pb-5 mobile:px-4 mobile:pb-0">
            {busy && (
              <div className="mb-3">
                {!isWeb && <Progress value={phase === "installing" ? 1 : ratio} />}
                <p className="mt-1.5 text-[12px] text-fg-muted tabular-nums">
                  {isWeb
                    ? t("updater.webInstalling")
                    : phase === "installing"
                    ? t(isAndroid ? "updater.androidInstalling" : "updater.installing")
                    : progress?.total
                      ? t("updater.downloading", { done: formatMb(progress.downloaded), total: formatMb(progress.total) })
                      : t("updater.preparing")}
                </p>
              </div>
            )}
            {phase === "error" && error && <p className="mb-3 text-[12px] leading-relaxed text-danger">{t("updater.failed", { message: error })}</p>}
            {!busy && manual && (
              <div className="mb-3 text-[12px] leading-relaxed text-fg-subtle">
                <p>{t("updater.manualHint")}</p>
                <code className="mt-1.5 block rounded-md bg-surface-3 px-2.5 py-1.5 font-mono text-[12px] text-fg select-all">{MANUAL_COMMAND}</code>
              </div>
            )}
            {!busy && !manual && (
              <p className="mb-3 text-[12px] leading-relaxed text-fg-subtle">
                {isAndroid ? t("updater.androidHint", { size: info.size ? formatMb(info.size) : "?" }) : t(isWeb ? "updater.webRestartHint" : "updater.restartHint")}
              </p>
            )}
            {/* 手机：主按钮占满一行放在最上（拇指区），「跳过 / 稍后」各占一半 */}
            <div className="flex justify-end gap-2 mobile:flex-wrap mobile:[&>button]:h-11 mobile:[&>button]:flex-1">
              <Button variant="ghost" className="mr-auto text-fg-subtle mobile:mr-0" disabled={busy} onClick={skip}>
                {t("updater.skip")}
              </Button>
              <Button variant={manual ? "primary" : "ghost"} disabled={busy} onClick={close}>
                {manual ? t("updater.gotIt") : t("updater.later")}
              </Button>
              {!manual && (
                <Button variant="primary" className="mobile:order-first mobile:basis-full" loading={busy} disabled={busy} onClick={() => void install()}>
                  <Download />
                  {phase === "error" ? t("updater.retry") : t("updater.install")}
                </Button>
              )}
            </div>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
