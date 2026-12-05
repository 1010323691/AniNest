import { useEffect, useState, type ReactNode } from "react";
import { FolderOpen } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { FieldMessage } from "@/components/ui/field-message";
import { cn } from "@/lib/utils";

export function SettingsSection({ title, id, children }: { title: string; id?: string; children: ReactNode }) {
  return (
    <section id={id} className="animate-slide-up scroll-mt-6">
      <h2 className="mb-2 px-1 text-[13px] font-medium text-fg-muted">{title}</h2>
      <div className="divide-y divide-border overflow-hidden rounded-xl border border-border bg-surface-2 shadow-card">{children}</div>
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
    <div className={cn("flex min-h-14 gap-6 px-5 py-3", stacked ? "flex-col gap-2.5" : "items-center justify-between")}>
      {/* 占满剩余宽度：提示文字是绝对定位的单行，宽度跟随这一列 */}
      <div className="min-w-0 flex-1">
        {htmlFor ? (
          <label htmlFor={htmlFor} className="block text-[14px]">
            {label}
          </label>
        ) : (
          <span className="block text-[14px]">{label}</span>
        )}
        {showMessage && <FieldMessage hint={hint} error={error} />}
      </div>
      <div className="flex shrink-0 items-center gap-2">{children}</div>
    </div>
  );
}

export function DirectoryField({ id, value, onPick }: { id: string; value: string; onPick: () => void }) {
  const { t } = useTranslation();
  return (
    <div className="flex w-full items-center gap-2">
      <div
        id={id}
        data-selectable
        title={value}
        className="flex h-8 min-w-0 flex-1 items-center rounded-md bg-surface-3 px-3 font-mono text-xs text-fg-muted"
      >
        <span className="truncate">{value}</span>
      </div>
      <Button size="sm" variant="outline" onClick={onPick}>
        <FolderOpen />
        {t("common.change")}
      </Button>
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
