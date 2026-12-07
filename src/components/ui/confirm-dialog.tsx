import type { ReactNode } from "react";
import { AlertDialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import { Button } from "./button";
import { sheetOnMobile, sheetActionsOnMobile } from "@/lib/mobile";
import { cn } from "@/lib/utils";

interface ConfirmDialogProps {
  trigger: ReactNode;
  title: string;
  description: string;
  confirmLabel: string;
  danger?: boolean;
  onConfirm: () => void;
}

export function ConfirmDialog({ trigger, title, description, confirmLabel, danger, onConfirm }: ConfirmDialogProps) {
  const { t } = useTranslation();
  return (
    <AlertDialog.Root>
      <AlertDialog.Trigger asChild>{trigger}</AlertDialog.Trigger>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <AlertDialog.Content
          className={cn("fixed top-1/2 left-1/2 z-50 w-[min(420px,90vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop", sheetOnMobile)}
        >
          <AlertDialog.Title className="text-base font-semibold mobile:text-[17px]">{title}</AlertDialog.Title>
          <AlertDialog.Description className="mt-2 text-[13px] text-fg-muted mobile:text-sm">{description}</AlertDialog.Description>
          <div className={cn("mt-6 flex justify-end gap-2", sheetActionsOnMobile)}>
            <AlertDialog.Cancel asChild>
              <Button variant="ghost">{t("common.cancel")}</Button>
            </AlertDialog.Cancel>
            <AlertDialog.Action asChild>
              <Button variant={danger ? "danger" : "primary"} onClick={onConfirm}>
                {confirmLabel}
              </Button>
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
