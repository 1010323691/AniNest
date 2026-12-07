import { CheckCircle2, Info, X, XCircle } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useToastStore, type ToastTone } from "@/stores/toast";
import { cn } from "@/lib/utils";

const icons: Record<ToastTone, typeof Info> = { default: Info, success: CheckCircle2, error: XCircle };
const tones: Record<ToastTone, string> = { default: "text-fg-muted", success: "text-success", error: "text-danger" };

export function Toaster() {
  const { t: tr } = useTranslation();
  const { toasts, dismiss } = useToastStore();
  return (
    <div aria-live="polite" className="pointer-events-none fixed right-5 bottom-5 z-[60] flex w-80 flex-col gap-2 mobile:right-4 mobile:bottom-[calc(4.25rem+env(safe-area-inset-bottom))] mobile:left-4 mobile:w-auto">
      {toasts.map((t) => {
        const Icon = icons[t.tone];
        return (
          <div
            key={t.id}
            role={t.tone === "error" ? "alert" : "status"}
            className="pointer-events-auto flex animate-slide-up items-start gap-3 rounded-lg border border-border-strong bg-overlay p-3.5 shadow-pop backdrop-blur-xl"
          >
            <Icon className={cn("mt-0.5 size-4 shrink-0", tones[t.tone])} />
            <div className="min-w-0 flex-1">
              <p className="text-[13px] font-medium mobile:text-sm">{t.title}</p>
              {t.description && <p className="mt-0.5 text-xs break-all text-fg-muted">{t.description}</p>}
            </div>
            <button aria-label={tr("common.dismiss")} onClick={() => dismiss(t.id)} className="text-fg-subtle hover:text-fg mobile:-m-3 mobile:flex mobile:size-11 mobile:items-center mobile:justify-center">
              <X className="size-4" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
