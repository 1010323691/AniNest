import type { ReactNode } from "react";
import { Dialog } from "radix-ui";
import { X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";

interface SheetProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title?: ReactNode;
  /** 标题下的一行说明 */
  description?: ReactNode;
  children: ReactNode;
  /** 底部固定区（按钮行），不随内容滚动 */
  footer?: ReactNode;
  /** 危险确认等：不允许点遮罩关闭 */
  modalOnly?: boolean;
  className?: string;
}

/**
 * 手机端底部抽屉：贴底、顶部拖拽条、最高 90dvh，内容超出时在抽屉内滚动，底部让出安全区。
 * 系统返回手势 / Esc 关闭。只在手机布局下使用；PC 仍用各自的居中弹窗。
 */
export function Sheet({ open, onOpenChange, title, description, children, footer, modalOnly, className }: SheetProps) {
  const { t } = useTranslation();
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/45" />
        <Dialog.Content
          aria-describedby={undefined}
          onPointerDownOutside={(e) => modalOnly && e.preventDefault()}
          onInteractOutside={(e) => modalOnly && e.preventDefault()}
          className={cn(
            "fixed inset-x-0 bottom-0 z-50 flex max-h-[90dvh] animate-sheet-up flex-col rounded-t-[20px] bg-surface-2 shadow-pop outline-none",
            className,
          )}
        >
          <div aria-hidden className="mx-auto mt-2 mb-1 h-[5px] w-9 shrink-0 rounded-full bg-border-strong" />
          {title ? (
            <div className="flex shrink-0 items-start justify-between gap-2 px-4 pt-1 pb-2">
              <div className="min-w-0 pt-2.5">
                <Dialog.Title className="text-[17px] font-semibold">{title}</Dialog.Title>
                {description && <Dialog.Description className="mt-1 text-[13px] text-fg-muted">{description}</Dialog.Description>}
              </div>
              <Dialog.Close aria-label={t("common.close")} className="-mr-2 flex size-11 shrink-0 items-center justify-center rounded-full text-fg-muted active:bg-surface-3">
                <X className="size-5" />
              </Dialog.Close>
            </div>
          ) : (
            <Dialog.Title className="sr-only">{t("common.more")}</Dialog.Title>
          )}
          <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 pb-3">{children}</div>
          {footer && <div className="flex shrink-0 gap-2.5 px-4 pt-2 pb-[max(1rem,env(safe-area-inset-bottom))] [&>*]:h-12 [&>*]:flex-1 [&>*]:text-base">{footer}</div>}
          {!footer && <div className="h-[max(0.75rem,env(safe-area-inset-bottom))] shrink-0" />}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** 操作表中的一行：高 52px，图标 + 文字，危险项红色 */
export function SheetItem({
  children,
  onSelect,
  danger,
  disabled,
  hint,
}: {
  children: ReactNode;
  onSelect: () => void;
  danger?: boolean;
  disabled?: boolean;
  /** 行尾的灰色说明，如不可用原因、当前值 */
  hint?: ReactNode;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onSelect}
      className={cn(
        "flex min-h-[52px] w-full items-center gap-3 border-b border-border text-left text-base last:border-b-0 active:bg-surface-3 disabled:opacity-50 [&_svg]:size-5 [&_svg]:shrink-0",
        danger ? "text-danger" : "text-fg [&_svg]:text-fg-muted",
      )}
    >
      <span className="flex min-w-0 flex-1 items-center gap-3">{children}</span>
      {hint && <span className="shrink-0 text-[13px] text-fg-muted">{hint}</span>}
    </button>
  );
}
