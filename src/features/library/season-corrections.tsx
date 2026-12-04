import { useState } from "react";
import { Dialog } from "radix-ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { ipc } from "@/services/ipc";
import type { AppError } from "@/types/app";
import type { CorrectionPreview } from "@/types/library";

/** 只读列出上一季目录里疑似续作的文件，由用户手动处理 */
export function SeasonCorrections() {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const audit = useQuery<CorrectionPreview[], AppError>({
    queryKey: ["season-corrections"], queryFn: ipc.auditSeasonCorrections, enabled: open,
  });

  return (
    <Dialog.Root open={open} onOpenChange={setOpen}>
      <Dialog.Trigger asChild><Button variant="ghost">{t("library.correction.title")}</Button></Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-40 bg-black/50" />
        <Dialog.Content className="fixed top-1/2 left-1/2 z-40 flex h-[min(36rem,85vh)] w-[min(46rem,92vw)] -translate-x-1/2 -translate-y-1/2 flex-col rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop">
          <Dialog.Title className="text-base font-semibold">{t("library.correction.title")}</Dialog.Title>
          <Dialog.Description className="mt-2 text-[13px] text-fg-muted">{t("library.correction.description")}</Dialog.Description>
          <div className="mt-4 min-h-0 flex-1 overflow-y-auto text-[13px]" aria-busy={audit.isFetching}>
            {audit.isPending ? <p>{t("library.correction.checking")}</p> : audit.isError ? (
              <p role="alert">{audit.error.message}</p>
            ) : audit.data.length === 0 ? <p>{t("library.correction.empty")}</p> : (
              <ul className="divide-y divide-border">
                {audit.data.map((row) => (
                  <li key={row.mediaId} className="py-3">
                    <p className="truncate" title={row.oldTitle}>{t("library.correction.episode", { title: row.oldTitle, episode: row.oldEpisode })}</p>
                    <p className="truncate text-xs text-fg-muted" title={row.oldPath}>{row.oldPath}</p>
                    {row.target && (
                      <>
                        <p className="mt-1 truncate" title={row.target.title}>→ {t("library.correction.episode", { title: row.target.title, episode: row.target.episode })}</p>
                        <p className="truncate text-xs text-fg-muted" title={row.target.path}>{row.target.path}</p>
                      </>
                    )}
                    <p className="mt-1 text-xs text-fg-muted">{t(`library.correction.${row.status}`)}</p>
                  </li>
                ))}
              </ul>
            )}
          </div>
          <div className="mt-4 flex shrink-0 justify-end gap-2">
            <Button variant="ghost" disabled={audit.isFetching} onClick={() => void audit.refetch()}>{t("library.correction.recheck")}</Button>
            <Dialog.Close asChild><Button variant="outline">{t("library.correction.close")}</Button></Dialog.Close>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
