import { useIsOnlineMode } from "@/hooks/useWatchMode";
import { AlertDialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { sheetOnMobile } from "@/lib/mobile";
import { cn } from "@/lib/utils";

/** 取消追番前按宿主当前模式说明文件保留规则 */
export function UnfollowDialog({ name, open, onOpenChange, onConfirm }: { name: string; open: boolean; onOpenChange: (v: boolean) => void; onConfirm: () => void }) {
  const online = useIsOnlineMode();
  const { t } = useTranslation();
  return (
    <AlertDialog.Root open={open} onOpenChange={onOpenChange}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <AlertDialog.Content className={cn("fixed top-1/2 left-1/2 z-50 w-[min(440px,90vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop", sheetOnMobile)}>
          <AlertDialog.Title className="text-base font-semibold mobile:text-[17px]">{t("follow.unfollowConfirmTitle", { name })}</AlertDialog.Title>
          <AlertDialog.Description className="mt-2 text-[13px] text-fg-muted mobile:text-sm">
            {t(online ? "follow.unfollowOnlineDesc" : "follow.unfollowDeleteDesc")}
          </AlertDialog.Description>
          {/* 手机：危险按钮在上、取消在下，各占满一行 */}
          <div className="mt-6 flex justify-end gap-2 mobile:flex-col-reverse mobile:[&>*]:h-12 mobile:[&>*]:w-full mobile:[&>*]:text-base">
            <AlertDialog.Cancel asChild>
              <Button variant="ghost" className="mobile:bg-surface-3">{t("common.cancel")}</Button>
            </AlertDialog.Cancel>
            <AlertDialog.Action asChild>
              <Button variant="danger" className="mobile:bg-danger mobile:text-white" onClick={onConfirm}>
                {t(online ? "follow.unfollow" : "follow.unfollowConfirm")}
              </Button>
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
