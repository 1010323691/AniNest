import { useEffect, useState } from "react";
import { Dialog } from "radix-ui";
import { useQuery } from "@tanstack/react-query";
import { ChevronLeft, ChevronRight, ChevronUp, Folder } from "lucide-react";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { Button } from "@/components/ui/button";
import { ipc } from "@/services/ipc";
import { isDesktopLocal } from "@/services/runtime";
import { useIsMobile } from "@/hooks/useMedia";
import { cn } from "@/lib/utils";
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
  const mobile = useIsMobile();
  // 面包屑：把当前路径拆成逐级可点的目录
  const crumbs = (current ?? "").split("/").filter(Boolean).map((name, i, all) => ({ name, path: `/${all.slice(0, i + 1).join("/")}` }));

  return (
    <Dialog.Root open={request != null} onOpenChange={(open) => !open && finish(null)}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <Dialog.Content
          className={cn(
            "fixed top-1/2 left-1/2 z-50 flex h-[min(30rem,80vh)] w-[min(32rem,92vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in flex-col rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop",
            // 手机：全屏页，顶栏 + 面包屑，目录列表占满，底部固定「选择此目录」
            "mobile:top-0 mobile:left-0 mobile:h-dvh mobile:w-full mobile:translate-x-0 mobile:translate-y-0 mobile:animate-sheet-up mobile:rounded-none mobile:border-0 mobile:bg-bg mobile:p-0 mobile:pt-[env(safe-area-inset-top)]",
          )}
        >
          {mobile ? (
            <>
              <div className="flex h-12 shrink-0 items-center gap-1 px-1">
                <button type="button" aria-label={t("common.cancel")} onClick={() => finish(null)} className="flex size-11 shrink-0 items-center justify-center rounded-full active:bg-surface-3">
                  <ChevronLeft className="size-6" />
                </button>
                <Dialog.Title className="min-w-0 flex-1 truncate pr-12 text-center text-[17px] font-semibold">{request?.title}</Dialog.Title>
              </div>
              <Dialog.Description className="sr-only">{current ?? ""}</Dialog.Description>
              <nav aria-label={t("dirPicker.path")} className="no-scrollbar flex shrink-0 items-center gap-1 overflow-x-auto px-4 pb-2 text-sm whitespace-nowrap">
                <button type="button" onClick={() => setPath("/")} className="flex h-9 shrink-0 items-center rounded-full bg-surface-2 px-3 text-fg-muted active:bg-surface-3">
                  /
                </button>
                {crumbs.map((c, i) => (
                  <span key={c.path} className="flex shrink-0 items-center gap-1">
                    <ChevronRight className="size-4 text-fg-subtle" />
                    <button
                      type="button"
                      onClick={() => setPath(c.path)}
                      className={cn("flex h-9 items-center rounded-full px-3 active:bg-surface-3", i === crumbs.length - 1 ? "bg-accent-soft font-semibold text-accent" : "bg-surface-2 text-fg")}
                    >
                      {c.name}
                    </button>
                  </span>
                ))}
              </nav>
            </>
          ) : (
            <>
              <Dialog.Title className="text-base font-semibold">{request?.title}</Dialog.Title>
              <Dialog.Description className="mt-1 truncate text-xs text-fg-muted" title={current}>{current ?? " "}</Dialog.Description>
            </>
          )}
          <div
            className="mt-3 min-h-0 flex-1 overflow-y-auto rounded-lg border border-border text-[13px] mobile:mx-4 mobile:mt-1 mobile:rounded-xl mobile:border-0 mobile:bg-surface-2 mobile:text-base"
            aria-busy={listing.isFetching}
          >
            {listing.isError ? (
              <p role="alert" className="p-3 text-danger">{listing.error.message}</p>
            ) : (
              <ul>
                {listing.data?.parent != null && (
                  <li>
                    <button
                      className="flex w-full items-center gap-2 px-3 py-2 text-left text-fg-muted hover:bg-surface-3 active:bg-surface-3 mobile:min-h-[52px] mobile:gap-3 mobile:border-b mobile:border-border mobile:px-4"
                      onClick={() => setPath(listing.data?.parent ?? undefined)}
                    >
                      <ChevronUp className="size-4 mobile:size-5" />
                      {t("dirPicker.up")}
                    </button>
                  </li>
                )}
                {listing.data?.dirs.map((name) => (
                  <li key={name}>
                    <button
                      className="flex w-full items-center gap-2 px-3 py-2 text-left hover:bg-surface-3 active:bg-surface-3 mobile:min-h-[52px] mobile:gap-3 mobile:border-b mobile:border-border mobile:px-4"
                      onClick={() => setPath(`${current?.replace(/\/$/, "")}/${name}`)}
                    >
                      <Folder className="size-4 shrink-0 text-fg-subtle mobile:size-5 mobile:text-accent" />
                      <span className="truncate mobile:flex-1">{name}</span>
                      {mobile && <ChevronRight className="size-4 shrink-0 text-fg-subtle" />}
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
          {mobile ? (
            <div className="shrink-0 border-t border-border bg-surface px-4 pt-3 pb-[max(0.75rem,env(safe-area-inset-bottom))]">
              <p className="mb-2 truncate text-xs text-fg-muted" data-selectable>
                {current ?? " "}
              </p>
              <Button variant="primary" className="h-12 w-full text-base" disabled={!current} onClick={() => finish(current ?? null)}>
                {t("dirPicker.chooseThis")}
              </Button>
            </div>
          ) : (
            <div className="mt-4 flex justify-end gap-2">
              <Button variant="ghost" onClick={() => finish(null)}>{t("common.cancel")}</Button>
              <Button variant="primary" disabled={!current} onClick={() => finish(current ?? null)}>{t("dirPicker.choose")}</Button>
            </div>
          )}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
