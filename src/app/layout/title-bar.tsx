import { useState } from "react";
import { AlertDialog } from "radix-ui";
import { Minus, Square, X, Copy } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Illustration } from "@/components/illustration";
import { useSettings } from "@/hooks/useSettings";
import { useWindowControls } from "@/hooks/useWindowControls";
import { ipc } from "@/services/ipc";
import { isWeb } from "@/services/runtime";
import { useUiStore } from "@/stores/ui";
import { cn } from "@/lib/utils";

/** 自定义标题栏：空白区域可拖动，双击最大化；右侧为 Windows 风格窗口按钮。网页版只保留同高度的留白，版面不变 */
export function TitleBar() {
  if (isWeb) return <div className="h-10 shrink-0" />;
  return <DesktopTitleBar />;
}

function DesktopTitleBar() {
  return (
    <div data-tauri-drag-region className="flex h-10 shrink-0 items-stretch justify-end">
      <WindowButtons />
    </div>
  );
}

/** 最小化 / 最大化 / 关闭三个按钮（桌面版无边框窗口）；标题栏与播放页顶栏共用 */
export function WindowButtons({ className }: { className?: string }) {
  const { t } = useTranslation();
  const { maximized, minimize, toggleMaximize, close } = useWindowControls();
  const { data: settings } = useSettings();
  const { trayHintShown, markTrayHintShown } = useUiStore();
  const [askTray, setAskTray] = useState(false);

  const onClose = () => {
    // 首次关闭且会留在托盘时说明一次，避免用户以为程序已退出
    if (settings?.general.minimizeToTray && !trayHintShown) setAskTray(true);
    else close();
  };

  const btn = "flex h-full w-[46px] items-center justify-center text-fg-muted transition-colors duration-100 hover:text-fg [&_svg]:size-[15px]";

  return (
    <>
      <div className={cn("flex", className)}>
        <button aria-label={t("window.minimize")} className={cn(btn, "hover:bg-surface-3")} onClick={minimize}>
          <Minus strokeWidth={1.5} />
        </button>
        <button aria-label={maximized ? t("window.restore") : t("window.maximize")} className={cn(btn, "hover:bg-surface-3")} onClick={toggleMaximize}>
          {maximized ? <Copy strokeWidth={1.5} className="!size-[13px] -scale-x-100" /> : <Square strokeWidth={1.5} className="!size-[12px]" />}
        </button>
        <button aria-label={t("window.close")} className={cn(btn, "hover:bg-[#e81123] hover:text-white")} onClick={onClose}>
          <X strokeWidth={1.5} className="!size-[17px]" />
        </button>
      </div>

      <AlertDialog.Root open={askTray} onOpenChange={setAskTray}>
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
          <AlertDialog.Content className="fixed top-1/2 left-1/2 z-50 w-[min(440px,90vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop">
            <div className="flex gap-4">
              <Illustration name="goodbye" className="-my-1 size-16" />
              <div className="min-w-0">
                <AlertDialog.Title className="text-base font-semibold">{t("tray.title")}</AlertDialog.Title>
                <AlertDialog.Description className="mt-2 text-[13px] leading-relaxed text-fg-muted">{t("tray.desc")}</AlertDialog.Description>
              </div>
            </div>
            <div className="mt-6 flex justify-end gap-2">
              <Button
                variant="ghost"
                onClick={() => {
                  markTrayHintShown();
                  void ipc.quitApp();
                }}
              >
                {t("tray.quit")}
              </Button>
              <Button
                variant="primary"
                onClick={() => {
                  markTrayHintShown();
                  setAskTray(false);
                  close();
                }}
              >
                {t("tray.keep")}
              </Button>
            </div>
          </AlertDialog.Content>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </>
  );
}
