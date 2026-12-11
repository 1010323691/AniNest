import { useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link2 } from "lucide-react";
import { Dialog } from "radix-ui";
import { useNavigate } from "react-router";
import { useTranslation } from "react-i18next";
import { Cover } from "@/components/anime/cover";
import { Button } from "@/components/ui/button";
import { SearchInput } from "@/components/ui/search-input";
import { Skeleton } from "@/components/ui/skeleton";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import { sheetActionsOnMobile, sheetOnMobile } from "@/lib/mobile";
import { cn } from "@/lib/utils";
import type { AppError } from "@/types/app";
import { displayName, type AnimeSummary, type Page } from "@/types/anime";

/**
 * 未识别的本地番剧手动匹配到 Bangumi 条目：搜索、选中后改归属（不移动文件）。
 * 默认匹配后跳到番剧详情页；`stay` 时留在原页面（「我的番剧」网格里就地匹配，卡片随即并到对应番剧上）
 */
export function MatchDialog({ title, trigger, stay }: { title: string; trigger?: ReactNode; stay?: boolean }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const navigate = useNavigate();
  const [open, setOpen] = useState(false);
  const [keyword, setKeyword] = useState(() => {
    const movie = title.split(" 剧场版 / ")[1];
    return movie?.replace(/ \(\d{4}\)$/, "") ?? title.replace(/ \/ Season \d+$/, "");
  });
  const k = keyword.trim();
  const results = useQuery<Page<AnimeSummary>, AppError>({
    queryKey: ["match-search", k],
    queryFn: () => ipc.searchAnime(k),
    enabled: open && k.length > 0,
    staleTime: 60_000,
  });
  const match = useMutation<number, AppError, AnimeSummary>({
    mutationFn: (a) => ipc.matchLibraryTitle(title, a.id),
    onSuccess: (n, a) => {
      void qc.invalidateQueries({ queryKey: queryKeys.library });
      void qc.invalidateQueries({ queryKey: ["library-files"] });
      void qc.invalidateQueries({ queryKey: queryKeys.subscriptions });
      toast.success(t("library.matchDone", { count: n, title: displayName(a) }));
      setOpen(false);
      if (!stay) navigate(`/anime/${a.id}`, { replace: true });
    },
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });

  return (
    <Dialog.Root open={open} onOpenChange={setOpen}>
      <Dialog.Trigger asChild>
        {trigger ?? (
          <Button size="lg" variant="secondary">
            <Link2 />
            {t("library.match")}
          </Button>
        )}
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <Dialog.Content
          className={cn(
            "fixed top-1/2 left-1/2 z-50 flex max-h-[80vh] w-[min(560px,92vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in flex-col rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop",
            // 手机：接近全屏的底部抽屉，结果列表在抽屉内滚动
            sheetOnMobile,
            "mobile:h-[90dvh] mobile:overflow-hidden mobile:px-4 mobile:pt-5",
          )}
        >
          <Dialog.Title className="text-base font-semibold mobile:text-[17px]">{t("library.matchTitle")}</Dialog.Title>
          <Dialog.Description className="mt-1 text-[13px] text-fg-muted mobile:text-sm">{t("library.matchDesc")}</Dialog.Description>
          <SearchInput value={keyword} onChange={setKeyword} placeholder={t("library.matchPlaceholder")} className="mt-4 w-full" />
          <div className="mt-3 min-h-0 flex-1 overflow-y-auto">
            {results.isFetching && !results.data ? (
              <div className="flex flex-col gap-2">
                {Array.from({ length: 4 }, (_, i) => (
                  <Skeleton key={i} className="h-16 rounded-md" />
                ))}
              </div>
            ) : results.isError ? (
              <p className="py-6 text-center text-[13px] text-danger">{results.error.message}</p>
            ) : results.data?.items.length ? (
              <ul className="flex flex-col gap-1">
                {results.data.items.map((a) => (
                  <li key={a.id}>
                    <button
                      disabled={match.isPending}
                      onClick={() => match.mutate(a)}
                      className="flex w-full items-center gap-3 rounded-md p-2 text-left transition-colors hover:bg-surface-3 active:bg-surface-3 disabled:opacity-50 mobile:min-h-[60px] mobile:px-1"
                    >
                      <Cover src={a.cover} alt={displayName(a)} className="aspect-[2/3] w-10 shrink-0 rounded" />
                      <span className="min-w-0 flex-1">
                        <span className="block truncate text-[13.5px] font-medium mobile:text-[15px]">{displayName(a)}</span>
                        <span className="block truncate text-xs text-fg-subtle mobile:text-fg-muted">{[a.name !== displayName(a) && a.name, a.airDate].filter(Boolean).join(" · ")}</span>
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            ) : (
              k && <p className="py-6 text-center text-[13px] text-fg-muted">{t("library.matchEmpty")}</p>
            )}
          </div>
          <div className={cn("mt-4 flex justify-end", sheetActionsOnMobile)}>
            <Dialog.Close asChild>
              <Button variant="ghost">{t("common.cancel")}</Button>
            </Dialog.Close>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
