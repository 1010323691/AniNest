import { cn } from "@/lib/utils";

/**
 * 字段下方的固定消息槽：hint 与 error 共用同一行高度，出错时在原位交叉淡入，
 * 不新增行、不改变行高，避免校验提示引起布局位移。超长文本单行截断，悬停看全文。
 */
export function FieldMessage({ hint, error, className }: { hint?: string; error?: string; className?: string }) {
  return (
    <div className={cn("relative mt-0.5 h-[18px] text-xs leading-[18px] mobile:h-auto mobile:min-h-[18px]", className)}>
      <p
        aria-hidden={!!error}
        title={hint}
        // 手机上没有悬停看全文：说明文字完整换行显示
        className={cn("absolute inset-0 truncate text-fg-subtle transition-opacity duration-150 mobile:static mobile:overflow-visible mobile:whitespace-normal mobile:text-fg-muted", error ? "opacity-0" : "opacity-100")}
      >
        {hint}
      </p>
      <p
        role="alert"
        title={error}
        className={cn("absolute inset-0 truncate text-danger transition-opacity duration-150 mobile:overflow-visible mobile:whitespace-normal mobile:bg-surface-2", error ? "opacity-100" : "opacity-0")}
      >
        {error}
      </p>
    </div>
  );
}
