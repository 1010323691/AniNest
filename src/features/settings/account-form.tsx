import { forwardRef, useId, useState, type InputHTMLAttributes, type ReactNode, type Ref } from "react";
import { Eye, EyeOff, type LucideIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";

/** 当前显示的提示；没有时留空，但位置不变 */
export interface FormMessage {
  tone: "hint" | "error";
  text: string;
}

/**
 * 不挤动布局的提示：把这个位置可能出现的文案都隐形叠在同一格里，高度始终等于其中最高的一条。
 * 宽度、语言或字号变化时高度跟着变，提示出现、消失或换行都不会移动其他内容，也不截断
 */
export function ReservedMessage({ ref, id, message, reserve, className }: { ref?: Ref<HTMLDivElement>; id?: string; message: FormMessage | null; reserve: string[]; className?: string }) {
  return (
    <div ref={ref} className={cn("grid text-xs leading-4 *:[grid-area:1/1]", className)}>
      {reserve.map((text) => (
        <span key={text} aria-hidden className="invisible">
          {text}
        </span>
      ))}
      <p id={id} role={message?.tone === "error" ? "alert" : "status"} className={cn("min-w-0 break-words", message?.tone === "error" ? "text-danger" : "text-fg-muted")}>
        {message && (
          <span key={message.text} className="block animate-fade-in">
            {message.text}
          </span>
        )}
      </p>
    </div>
  );
}

interface FieldProps extends Omit<InputHTMLAttributes<HTMLInputElement>, "placeholder"> {
  label: string;
  icon: LucideIcon;
  message: FormMessage | null;
  /** 这个字段可能出现的全部提示，用来预留高度 */
  reserve: string[];
  /** 输入框右侧的操作 */
  trailing?: ReactNode;
  /** 提示行右侧的链接，与提示共用一行 */
  aside?: ReactNode;
}

/** 账号表单的输入框：标签在框内，聚焦或有内容时缩到上方，始终看得到在填什么 */
export const Field = forwardRef<HTMLInputElement, FieldProps>(({ label, icon: Icon, message, reserve, trailing, aside, className, ...props }, ref) => {
  const id = useId();
  const invalid = message?.tone === "error";
  return (
    <div data-field>
      <div
        className={cn(
          "flex h-11 items-center rounded-lg border bg-surface-3/45 pl-3 transition-[border-color,background-color,box-shadow] duration-150",
          "focus-within:bg-surface-2 focus-within:shadow-[0_0_0_3px_var(--accent-soft)]",
          invalid ? "border-danger focus-within:shadow-[0_0_0_3px_var(--danger-soft)]" : "border-border-strong focus-within:border-accent hover:not-focus-within:border-fg-subtle",
        )}
      >
        <Icon aria-hidden strokeWidth={1.75} className={cn("size-4 shrink-0", invalid ? "text-danger" : "text-fg-subtle")} />
        <div className={cn("relative ml-2.5 h-full min-w-0 flex-1", !trailing && "mr-3")}>
          <input
            ref={ref}
            id={id}
            // 占位符只用来判断有没有内容，文字由标签承担
            placeholder=" "
            aria-invalid={invalid || undefined}
            aria-describedby={`${id}-message`}
            className={cn("peer absolute inset-0 w-full bg-transparent pt-[15px] text-sm text-fg mobile:text-[15px] focus-visible:outline-none", className)}
            {...props}
          />
          <label
            htmlFor={id}
            className={cn(
              "pointer-events-none absolute inset-x-0 top-[11px] origin-left truncate text-sm leading-5 text-fg-muted mobile:text-[15px] transition-transform duration-150",
              "peer-focus:-translate-y-[9px] peer-focus:scale-[0.76] peer-not-placeholder-shown:-translate-y-[9px] peer-not-placeholder-shown:scale-[0.76] peer-autofill:-translate-y-[9px] peer-autofill:scale-[0.76]",
            )}
          >
            {label}
          </label>
        </div>
        {trailing}
      </div>
      {/* 一行提示连同上下留白正好 28px，也就是各栏之间的间距 */}
      <div className="flex gap-2 px-1 py-1.5">
        <ReservedMessage id={`${id}-message`} message={message} reserve={reserve} className="min-h-4 min-w-0 flex-1" />
        {aside}
      </div>
    </div>
  );
});
Field.displayName = "Field";

/** 带「显示密码」的输入框 */
export const PasswordField = forwardRef<HTMLInputElement, Omit<FieldProps, "trailing" | "type">>((props, ref) => {
  const { t } = useTranslation();
  const [visible, setVisible] = useState(false);
  const Icon = visible ? EyeOff : Eye;
  return (
    <Field
      ref={ref}
      {...props}
      type={visible ? "text" : "password"}
      autoCapitalize="none"
      autoCorrect="off"
      spellCheck={false}
      trailing={
        <button
          type="button"
          aria-label={visible ? t("settings.account.hidePassword") : t("settings.account.showPassword")}
          // 不抢输入框的焦点，手机键盘不会收起
          onPointerDown={(e) => e.preventDefault()}
          onClick={() => setVisible((v) => !v)}
          className="flex h-full w-10 shrink-0 mobile:w-11 items-center justify-center rounded-lg text-fg-subtle transition-colors hover:text-fg"
        >
          <Icon aria-hidden strokeWidth={1.75} className="size-4" />
        </button>
      }
    />
  );
});
PasswordField.displayName = "PasswordField";
