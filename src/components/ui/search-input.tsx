import { useEffect, useState } from "react";
import { Search, X } from "lucide-react";
import { cn } from "@/lib/utils";

/** 搜索框：输入停顿 400ms 后触发；Esc 清空。`pill`：手机顶栏里的灰底胶囊样式 */
export function SearchInput({ value, onChange, placeholder, className, pill }: { value: string; onChange: (v: string) => void; placeholder: string; className?: string; pill?: boolean }) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  useEffect(() => {
    if (draft === value) return;
    const id = window.setTimeout(() => onChange(draft.trim()), 400);
    return () => window.clearTimeout(id);
  }, [draft, value, onChange]);

  return (
    <div className={cn("relative", className)}>
      <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-fg-subtle" />
      <input
        type="search"
        value={draft}
        placeholder={placeholder}
        aria-label={placeholder}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") onChange(draft.trim());
          if (e.key === "Escape") {
            setDraft("");
            onChange("");
          }
        }}
        className={cn(
          "h-9 w-full rounded-lg border border-border-strong bg-surface-2 pr-9 pl-9 text-[13px] text-fg transition-colors placeholder:text-fg-subtle hover:border-fg-subtle focus-visible:border-accent focus-visible:outline-none [&::-webkit-search-cancel-button]:hidden",
          pill ? "h-10 rounded-full border-transparent bg-surface-3 focus-visible:bg-surface-2" : "mobile:h-11",
        )}
      />
      {draft && (
        <button
          aria-label="Clear"
          onClick={() => {
            setDraft("");
            onChange("");
          }}
          className="absolute top-1/2 right-1 flex size-8 -translate-y-1/2 items-center justify-center rounded-md text-fg-subtle hover:bg-surface-3 hover:text-fg"
        >
          <X className="size-3.5" />
        </button>
      )}
    </div>
  );
}
