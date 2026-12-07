import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { FolderOpen } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { FieldMessage } from "@/components/ui/field-message";
import { cn } from "@/lib/utils";

/** 高级设置折叠区里的分组：标题小一号、灰色，和页面一级分区区分开 */
export const NestedSections = createContext(false);

export function SettingsSection({ title, id, children }: { title: string; id?: string; children: ReactNode }) {
  const nested = useContext(NestedSections);
  return (
    <section id={id} className="animate-slide-up scroll-mt-6">
      <h2 className={nested ? "mb-2 px-1 text-[13px] font-medium text-fg-muted mobile:text-sm" : "mb-3 text-base font-bold mobile:mb-2 mobile:px-1 mobile:text-[15px]"}>{title}</h2>
      <div className={cn("divide-y divide-border overflow-hidden rounded-xl bg-surface-2 shadow-card", nested && "border border-border")}>{children}</div>
    </section>
  );
}

interface SettingRowProps {
  label: string;
  hint?: string;
  error?: string;
  htmlFor?: string;
  children: ReactNode;
  stacked?: boolean;
}

export function SettingRow(props: SettingRowProps) {
  const { label, hint, error, htmlFor, children, stacked } = props;
  // 传了 error 属性（即使当前为 undefined）的行都可能出错，始终预留消息槽
  const showMessage = !!hint || "error" in props;
  return (
    <div
      className={cn(
        "flex min-h-14 gap-6 px-5 py-3 mobile:px-4",
        stacked ? "flex-col gap-2.5" : "items-center justify-between mobile:flex-wrap mobile:gap-x-3 mobile:gap-y-2.5",
        // 手机：文本输入框、超过 3 项的分段控件放不下一行，改为上下两栏、控件占满整行；开关、数字、短选项仍在行内
        !stacked && "mobile:has-[input:not([type=number]):not([type=checkbox])]:flex-col mobile:has-[input:not([type=number]):not([type=checkbox])]:items-stretch",
        !stacked && "mobile:has-[[role=radiogroup]]:flex-col mobile:has-[[role=radiogroup]]:items-stretch",
      )}
    >
      {/* 占满剩余宽度：提示文字是绝对定位的单行，宽度跟随这一列 */}
      <div className="min-w-0 flex-1 mobile:min-w-[8.5rem]">
        {htmlFor ? (
          <label htmlFor={htmlFor} className="block text-[14px] mobile:text-[15px]">
            {label}
          </label>
        ) : (
          <span className="block text-[14px] mobile:text-[15px]">{label}</span>
        )}
        {showMessage && <FieldMessage hint={hint} error={error} />}
      </div>
      <div className="flex shrink-0 items-center gap-2 mobile:max-w-full mobile:flex-wrap mobile:[&_input:not([type=number])]:w-full mobile:[&>button:not([role=switch])]:h-10">{children}</div>
    </div>
  );
}

export function DirectoryField({ id, value, onPick, onOpen }: { id: string; value: string; onPick: () => void; onOpen?: () => void }) {
  const { t } = useTranslation();
  return (
    <div className="flex w-full items-center gap-2">
      <div
        id={id}
        data-selectable
        title={value}
        className="flex h-9 min-w-0 flex-1 items-center rounded-lg bg-surface-3 px-3 font-mono text-xs text-fg-muted mobile:h-11 mobile:text-[13px]"
      >
        <span className="truncate">{value}</span>
      </div>
      <Button size="sm" variant="outline" className="mobile:h-11" onClick={onPick}>
        <FolderOpen />
        {t("common.change")}
      </Button>
      {onOpen && (
        <Button size="sm" variant="outline" className="mobile:h-11" onClick={onOpen}>
          {t("common.open")}
        </Button>
      )}
    </div>
  );
}

/** 文本/数字输入：失焦或回车时提交，Esc 撤销未提交的修改。 */
export function CommitInput({
  id,
  value,
  onCommit,
  type = "text",
  invalid,
  className,
  placeholder,
  min,
  max,
  step,
}: {
  id: string;
  value: string | number;
  onCommit: (raw: string) => void;
  type?: "text" | "number" | "password";
  invalid?: boolean;
  className?: string;
  placeholder?: string;
  min?: number;
  max?: number;
  /** 小数步长；给出时移动端弹出带小数点的键盘 */
  step?: number;
}) {
  const [draft, setDraft] = useState(String(value));
  useEffect(() => setDraft(String(value)), [value]);

  const commit = () => {
    if (draft.trim() !== String(value)) onCommit(draft.trim());
  };

  return (
    <Input
      id={id}
      type={type}
      inputMode={type === "number" ? (step && !Number.isInteger(step) ? "decimal" : "numeric") : undefined}
      min={min}
      max={max}
      step={step}
      value={draft}
      placeholder={placeholder}
      invalid={invalid}
      className={className}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
        if (e.key === "Escape") setDraft(String(value));
      }}
    />
  );
}
