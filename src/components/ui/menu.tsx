import { cloneElement, createContext, isValidElement, useContext, useState, type MouseEvent, type ReactElement, type ReactNode } from "react";
import { DropdownMenu } from "radix-ui";
import { useIsMobile } from "@/hooks/useMedia";
import { cn } from "@/lib/utils";
import { Sheet, SheetItem } from "./sheet";

/** 手机上菜单改为底部操作表：MenuItem 读取这个上下文，选中后关闭操作表 */
const SheetMenuContext = createContext<{ close: () => void } | null>(null);

/** 下拉菜单：外观与 Select 的弹层一致；手机上改为底部操作表 */
export function Menu({ trigger, children, align = "start", title }: { trigger: ReactNode; children: ReactNode; align?: "start" | "end"; title?: ReactNode }) {
  const mobile = useIsMobile();
  const [open, setOpen] = useState(false);

  if (mobile && isValidElement(trigger)) {
    const el = trigger as ReactElement<{ onClick?: (e: MouseEvent) => void }>;
    return (
      <>
        {cloneElement(el, {
          onClick: (e: MouseEvent) => {
            el.props.onClick?.(e);
            setOpen(true);
          },
        })}
        <SheetMenuContext.Provider value={{ close: () => setOpen(false) }}>
          <Sheet open={open} onOpenChange={setOpen} title={title}>
            <div className="flex flex-col">{children}</div>
          </Sheet>
        </SheetMenuContext.Provider>
      </>
    );
  }

  return (
    <DropdownMenu.Root modal={false}>
      <DropdownMenu.Trigger asChild>{trigger}</DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          align={align}
          sideOffset={6}
          className="z-50 min-w-44 animate-pop-in rounded-lg border border-border-strong bg-overlay p-1 shadow-pop backdrop-blur-xl"
        >
          {children}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

export function MenuItem({ children, onSelect, danger, disabled }: { children: ReactNode; onSelect: () => void; danger?: boolean; disabled?: boolean }) {
  const sheet = useContext(SheetMenuContext);
  if (sheet) {
    return (
      <SheetItem
        danger={danger}
        disabled={disabled}
        onSelect={() => {
          sheet.close();
          onSelect();
        }}
      >
        {children}
      </SheetItem>
    );
  }
  return (
    <DropdownMenu.Item
      disabled={disabled}
      onSelect={onSelect}
      className={cn(
        "flex h-9 cursor-pointer items-center gap-2.5 rounded-md px-3 text-[13px] outline-none select-none data-[disabled]:pointer-events-none data-[disabled]:opacity-50 [&_svg]:size-4",
        danger ? "text-danger data-[highlighted]:bg-danger-soft" : "text-fg data-[highlighted]:bg-surface-3 [&_svg]:text-fg-muted",
      )}
    >
      {children}
    </DropdownMenu.Item>
  );
}

export function MenuSeparator() {
  const sheet = useContext(SheetMenuContext);
  if (sheet) return null;
  return <DropdownMenu.Separator className="mx-1 my-1 h-px bg-border" />;
}
