import type { ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Dialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import { MessageSquareText, RefreshCw, Sparkles, type LucideIcon } from "lucide-react";
import { Illustration } from "@/components/illustration";
import { Button } from "@/components/ui/button";
import { useHeldDialog } from "@/features/download/held-downloads";
import { useWebPlayer } from "@/features/library/player-state";
import { useSourceBlocked } from "@/features/source-alert/source-alert-dialog";
import { useUpdateStore } from "@/features/updater/update-store";
import { useCloudStatus } from "@/hooks/useCloudStatus";
import { cn } from "@/lib/utils";
import { sheetOnMobile } from "@/lib/mobile";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { isRemoteBackend } from "@/services/runtime";
import type { AppError } from "@/types/app";
import type { CloudStatus } from "@/types/danmaku";

/**
 * 一次性的登录引导：首次使用（走完启动向导）或从没有账号功能的版本升级上来（看完更新内容）后弹一次。
 * 看过与否记在后端：同一台服务器的各个浏览器合起来只弹一次。登录过账号的不弹
 */
export function LoginGuideDialog({ pathname, onNavigate }: { pathname: string; onNavigate: (to: string) => void }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const wanted = useCloudStatus().data?.loginGuide === true;
  const onboarding = useQuery({ queryKey: queryKeys.appInfo, queryFn: ipc.getAppInfo, staleTime: Infinity }).data?.onboarding !== false;
  // 别的弹窗或播放器开着、正在设置里时先不打扰
  const sourceBlocked = useSourceBlocked(pathname);
  const updating = useUpdateStore((s) => s.open);
  const held = useHeldDialog((s) => s.open);
  const playing = useWebPlayer((s) => s.source !== null);
  const open = wanted && !onboarding && !sourceBlocked && !updating && !held && !playing && !pathname.startsWith("/settings");

  const finish = (login: boolean) => {
    // 先改本机状态：保存失败也不会在这次运行里又弹出来
    qc.setQueryData<CloudStatus>(queryKeys.cloudStatus, (s) => s && { ...s, loginGuide: false });
    ipc.finishLoginGuide().catch((e: AppError) => console.warn("记录登录引导失败", e));
    if (login) onNavigate("/settings?focus=account");
  };

  return (
    <Dialog.Root open={open} onOpenChange={(v) => !v && finish(false)}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <Dialog.Content
          onOpenAutoFocus={(e) => e.preventDefault()}
          // 误触空白处不算看过
          onInteractOutside={(e) => e.preventDefault()}
          className={cn("fixed top-1/2 left-1/2 z-50 flex max-h-[min(640px,90vh)] w-[min(420px,92vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in flex-col overflow-hidden rounded-2xl border border-border-strong bg-surface-2 shadow-pop", sheetOnMobile)}
        >
          <div className="relative flex shrink-0 flex-col items-center bg-[linear-gradient(160deg,var(--sakura-soft),var(--mint-soft)_70%,transparent)] px-6 pt-6 pb-4 text-center">
            <Sparkles aria-hidden className="absolute top-6 left-8 size-4 text-apricot" strokeWidth={1.75} />
            <Sparkles aria-hidden className="absolute top-14 right-9 size-3 text-sakura" strokeWidth={1.75} />
            <Illustration name="subscription" className="size-28 max-h-[22vh]" />
            <Dialog.Title className="mt-2 text-lg font-semibold">{t("loginGuide.title")}</Dialog.Title>
            <Dialog.Description className="mt-1 text-[13px] text-fg-muted">{t("loginGuide.subtitle")}</Dialog.Description>
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto px-6 py-3 mobile:px-4">
            <ul className="flex flex-col gap-2">
              <Perk icon={MessageSquareText} tone="bg-accent-soft text-accent" title={t("loginGuide.danmaku")}>{t("loginGuide.danmakuDesc")}</Perk>
              <Perk icon={RefreshCw} tone="bg-success/12 text-success" title={t("loginGuide.sync")}>{t("loginGuide.syncDesc")}</Perk>
            </ul>
            <div className="mt-3 space-y-1 text-[12px] leading-relaxed text-fg-muted">
              <p>{t("loginGuide.optional")}</p>
              {isRemoteBackend() && <p>{t("loginGuide.server")}</p>}
            </div>
          </div>

          <div className="flex shrink-0 justify-end gap-2 px-6 pt-1 pb-5 mobile:px-4 mobile:pb-0 mobile:[&>button]:h-12 mobile:[&>button]:flex-1 mobile:[&>button]:text-base">
            <Button variant="ghost" onClick={() => finish(false)}>{t("loginGuide.later")}</Button>
            <Button variant="primary" onClick={() => finish(true)}>{t("loginGuide.login")}</Button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function Perk({ icon: Icon, tone, title, children }: { icon: LucideIcon; tone: string; title: string; children: ReactNode }) {
  return (
    <li className="flex items-center gap-3 rounded-xl bg-surface-3/60 px-3 py-2.5">
      <span className={cn("flex size-9 shrink-0 items-center justify-center rounded-full", tone)}>
        <Icon className="size-[18px]" />
      </span>
      <span className="min-w-0">
        <span className="block text-sm font-medium">{title}</span>
        <span className="block text-[12px] leading-relaxed text-fg-muted">{children}</span>
      </span>
    </li>
  );
}
