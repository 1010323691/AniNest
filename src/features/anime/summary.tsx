import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useIsMobile } from "@/hooks/useMedia";
import { cn } from "@/lib/utils";

/**
 * 番剧简介：默认显示 4 行。展开时全文浮在原位置上方（不推开下面的剧集等内容），
 * 点「收起」、点面板外或按 Esc 关闭。只有文字确实被截断时才显示「展开」。
 */
export function Summary({ text }: { text: string }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [clamped, setClamped] = useState(false);
  const clampRef = useRef<HTMLParagraphElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  // 手机：3 行截断，原位展开 / 收起，不用浮层（窄屏上浮层会盖住整屏）
  const mobile = useIsMobile();
  const [inline, setInline] = useState(false);

  useLayoutEffect(() => {
    const el = clampRef.current;
    if (!el) return;
    const measure = () => setClamped(el.scrollHeight > el.clientHeight + 1);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [text]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    const onDown = (e: PointerEvent) => {
      if (!panelRef.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("keydown", onKey);
    document.addEventListener("pointerdown", onDown);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("pointerdown", onDown);
    };
  }, [open]);

  const body = "text-[13.5px] leading-relaxed whitespace-pre-line text-fg-muted mobile:text-sm";
  if (mobile) {
    return (
      <div className="relative">
        <p ref={clampRef} data-selectable className={cn(body, "leading-[1.7]", !inline && "line-clamp-3")}>
          {text}
        </p>
        {(clamped || inline) && (
          <button className="-mx-2 -my-2 h-11 px-2 text-sm text-accent" onClick={() => setInline((v) => !v)}>
            {inline ? t("anime.collapse") : t("anime.expand")}
          </button>
        )}
      </div>
    );
  }
  return (
    <div className="relative mt-1 max-w-3xl">
      <p ref={clampRef} data-selectable className={`${body} line-clamp-4`} aria-hidden={open || undefined}>
        {text}
      </p>
      {/* 按钮始终占位：有无「展开」不改变高度 */}
      <button className="mt-1.5 h-5 text-[13px] text-accent hover:underline disabled:invisible" disabled={!clamped} onClick={() => setOpen(true)}>
        {t("anime.expand")}
      </button>
      {open && (
        <div
          ref={panelRef}
          role="dialog"
          aria-label={t("anime.summary")}
          className="absolute -inset-x-4 -top-3 z-20 max-h-[min(60vh,32rem)] animate-fade-in overflow-y-auto rounded-xl border border-border bg-surface-2 px-4 pt-3 pb-3 shadow-pop"
        >
          <p data-selectable className={body}>
            {text}
          </p>
          <button className="mt-1.5 h-5 text-[13px] text-accent hover:underline" onClick={() => setOpen(false)} autoFocus>
            {t("anime.collapse")}
          </button>
        </div>
      )}
    </div>
  );
}
