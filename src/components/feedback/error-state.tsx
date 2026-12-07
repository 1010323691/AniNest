import { RotateCw } from "lucide-react";
import { Illustration } from "@/components/illustration";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";

export function ErrorState({ title, message, onRetry }: { title?: string; message?: string; onRetry?: () => void }) {
  const { t } = useTranslation();
  return (
    <div role="alert" className="flex flex-1 animate-fade-in flex-col items-center justify-center px-6 py-16 text-center mobile:px-4 mobile:py-10">
      <Illustration name="error" className="mb-3" />
      <h2 className="text-[17px] font-semibold">{title ?? t("common.errorTitle")}</h2>
      {message && (
        <p data-selectable className="mt-2 max-w-md text-[13px] break-all text-fg-muted mobile:text-sm">
          {message}
        </p>
      )}
      {onRetry && (
        <Button className="mt-6 mobile:h-11 mobile:min-w-40" onClick={onRetry}>
          <RotateCw />
          {t("common.retry")}
        </Button>
      )}
    </div>
  );
}
