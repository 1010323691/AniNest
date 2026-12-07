import { useEffect, useState } from "react";
import { Dialog } from "radix-ui";
import { useQuery } from "@tanstack/react-query";
import { ChevronUp, Folder } from "lucide-react";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { Button } from "@/components/ui/button";
import { ipc } from "@/services/ipc";
import { isDesktopLocal } from "@/services/runtime";
import type { AppError } from "@/types/app";
import type { DirListing } from "@/types/library";

interface PickerState {
  request: { title: string; initial?: string; resolve: (dir: string | null) => void } | null;
}

const usePicker = create<PickerState>(() => ({ request: null }));

/** 选择目录：桌面本地模式弹系统对话框；网页版与桌面远程模式在服务器（NAS / Docker 容器）的目录里浏览选择。取消时为 null */
export function chooseDirectory(title: string, initial?: string): Promise<string | null> {
  if (isDesktopLocal()) return ipc.pickDirectory(title, initial);
  return new Promise((resolve) => usePicker.setState({ request: { title, initial, resolve } }));
}

/** 网页版目录浏览对话框，挂在应用根部 */
export function DirectoryPickerHost() {
  const { t } = useTranslation();
  const request = usePicker((s) => s.request);
  const [path, setPath] = useState<string | undefined>();
  useEffect(() => setPath(request?.initial), [request]);
  const listing = useQuery<DirListing, AppError>({
    queryKey: ["list-dirs", path ?? ""],
    queryFn: () => ipc.listDirs(path),
    enabled: request != null,
  });
  const finish = (dir: string | null) => {
    request?.resolve(dir);
    usePicker.setState({ request: null });
  };
  const current = listing.data?.path;

  return (
    <Dialog.Root open={request != null} onOpenChange={(open) => !open && finish(null)}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <Dialog.Content className="fixed top-1/2 left-1/2 z-50 flex h-[min(30rem,80vh)] w-[min(32rem,92vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in flex-col rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop">
          <Dialog.Title className="text-base font-semibold">{request?.title}</Dialog.Title>
          <Dialog.Description className="mt-1 truncate text-xs text-fg-muted" title={current}>{current ?? " "}</Dialog.Description>
          <div className="mt-3 min-h-0 flex-1 overflow-y-auto rounded-lg border border-border text-[13px]" aria-busy={listing.isFetching}>
            {listing.isError ? (
              <p role="alert" className="p-3 text-danger">{listing.error.message}</p>
            ) : (
              <ul>
                {listing.data?.parent != null && (
                  <li>
                    <button className="flex w-full items-center gap-2 px-3 py-2 text-left text-fg-muted hover:bg-surface-3" onClick={() => setPath(listing.data?.parent ?? undefined)}>
                      <ChevronUp className="size-4" />
                      {t("dirPicker.up")}
                    </button>
                  </li>
                )}
                {listing.data?.dirs.map((name) => (
                  <li key={name}>
                    <button
                      className="flex w-full items-center gap-2 px-3 py-2 text-left hover:bg-surface-3"
                      onClick={() => setPath(`${current?.replace(/\/$/, "")}/${name}`)}
                    >
                      <Folder className="size-4 shrink-0 text-fg-subtle" />
                      <span className="truncate">{name}</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
          <div className="mt-4 flex justify-end gap-2">
            <Button variant="ghost" onClick={() => finish(null)}>{t("common.cancel")}</Button>
            <Button variant="primary" disabled={!current} onClick={() => finish(current ?? null)}>{t("dirPicker.choose")}</Button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
