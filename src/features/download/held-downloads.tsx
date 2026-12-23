import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CloudDownload, FolderInput, TriangleAlert } from "lucide-react";
import { Dialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { Cover } from "@/components/anime/cover";
import { chooseDirectory } from "@/components/directory-picker";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/segmented";
import { useWebPlayer } from "@/features/library/player-state";
import { useCloudSyncStatus } from "@/hooks/useCloudSync";
import { useIsOnlineMode, useWatchStatus } from "@/hooks/useWatchMode";
import { formatBytes } from "@/lib/format";
import { sheetActionsOnMobile, sheetOnMobile } from "@/lib/mobile";
import { cn } from "@/lib/utils";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { isDesktopLocal } from "@/services/runtime";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { HeldDownloads, HeldItem } from "@/types/cloud";

/** 已经提醒过的追番（订阅 ID）：点「稍后」之后不再自动弹出，直到又同步来新的番 */
const SEEN_KEY = "aninest.heldDownloadsSeen";

export const useHeldDialog = create<{ open: boolean; show: () => void; hide: () => void }>((set) => ({
  open: false,
  show: () => set({ open: true }),
  hide: () => set({ open: false }),
}));

/** 从账号同步来、还没确认下载的追番。只有桌面本地版能登录账号又能下载，在线追番模式不提示 */
function useHeldDownloads() {
  const online = useIsOnlineMode();
  const enabled = isDesktopLocal() && !online;
  const query = useQuery<HeldDownloads, AppError>({ queryKey: queryKeys.heldDownloads, queryFn: ipc.getHeldDownloads, enabled, staleTime: 10_000 });
  return enabled ? query.data : undefined;
}

type Scope = "unwatched" | "all";
const countOf = (item: HeldItem, scope: Scope) => (scope === "all" ? item.episodes : item.unwatched);

/** 选中的番要下几集、占多少空间；不知道播了几集的单独计数 */
function estimate(items: HeldItem[], scope: Scope, doubled: boolean) {
  let episodes = 0;
  let bytes = 0;
  let unknown = 0;
  for (const item of items) {
    const n = countOf(item, scope);
    if (n == null) unknown += 1;
    else {
      episodes += n;
      bytes += n * item.episodeSize;
    }
  }
  return { episodes, bytes: doubled ? bytes * 2 : bytes, unknown };
}

/** 「我的番剧」与下载页上的入口：弹窗关掉之后仍能找回来 */
export function HeldDownloadsBanner({ className }: { className?: string }) {
  const { t } = useTranslation();
  const plan = useHeldDownloads();
  const show = useHeldDialog((s) => s.show);
  if (!plan?.items.length) return null;
  const { bytes } = estimate(plan.items, "all", plan.doubled);
  return (
    <div className={cn("flex items-center gap-3 rounded-xl bg-surface-2 px-4 py-3 text-[13px] shadow-card", className)}>
      <CloudDownload aria-hidden className="size-4 shrink-0 text-accent" />
      <span className="min-w-0 flex-1 text-fg-muted">
        {t("heldDownloads.banner", { count: plan.items.length })}
        {bytes > 0 && ` · ${t("heldDownloads.bannerSize", { size: formatBytes(bytes) })}`}
      </span>
      <button type="button" onClick={show} className="shrink-0 font-medium text-accent hover:underline touch:min-h-10">
        {t("heldDownloads.view")}
      </button>
    </div>
  );
}

function readSeen(): number[] {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(SEEN_KEY) ?? "[]");
    return Array.isArray(ids) ? ids.filter((x) => typeof x === "number") : [];
  } catch {
    return [];
  }
}

/** 挂在应用根部：同步来新的番时自动弹出一次，之后从入口打开 */
export function HeldDownloadsDialog({ onNavigate }: { onNavigate: (to: string) => void }) {
  const plan = useHeldDownloads();
  const { open, show, hide } = useHeldDialog();
  const syncing = useCloudSyncStatus().data?.syncing === true;
  const onboarding = useQuery({ queryKey: queryKeys.appInfo, queryFn: ipc.getAppInfo, staleTime: Infinity }).data?.onboarding !== false;
  const playing = useWebPlayer((s) => s.source != null);
  const items = plan?.items;
  useEffect(() => {
    // 首次引导还没走完、同步还在进行、正在看片时先不弹
    if (onboarding || syncing || playing || !items?.length) return;
    const seen = readSeen();
    if (items.some((i) => !seen.includes(i.id))) {
      localStorage.setItem(SEEN_KEY, JSON.stringify(items.map((i) => i.id)));
      show();
    }
  }, [items, onboarding, syncing, playing, show]);
  return (
    <Dialog.Root open={open && !!items?.length} onOpenChange={(v) => !v && hide()}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <Dialog.Content
          className={cn(
            "fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[min(600px,92vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in flex-col rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop",
            sheetOnMobile,
            "mobile:px-4 mobile:pt-5",
          )}
        >
          {plan && <HeldForm plan={plan} onClose={hide} onNavigate={onNavigate} />}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function HeldForm({ plan, onClose, onNavigate }: { plan: HeldDownloads; onClose: () => void; onNavigate: (to: string) => void }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const status = useWatchStatus().data;
  const [scope, setScope] = useState<Scope>("unwatched");
  // 记没选的：打开期间又同步来的番默认选上
  const [skipped, setSkipped] = useState<ReadonlySet<number>>(new Set());
  const [importing, setImporting] = useState(false);
  const selectable = useMemo(() => plan.items.filter((i) => !i.needsRange), [plan.items]);
  const selected = selectable.filter((i) => !skipped.has(i.id));
  const { episodes, bytes, unknown } = estimate(selected, scope, plan.doubled);
  const free = [plan.downloadFree, plan.libraryFree].filter((v) => v != null);
  const short = free.length ? bytes - Math.min(...free) : 0;

  const start = useMutation<void, AppError>({
    mutationFn: () => ipc.startHeldDownloads(selected.map((i) => i.id), scope === "unwatched"),
    onSuccess: () => {
      toast.success(t("heldDownloads.started", { count: selected.length }));
      for (const queryKey of [queryKeys.heldDownloads, queryKeys.subscriptions, queryKeys.downloads]) void qc.invalidateQueries({ queryKey });
      if (selected.length === plan.items.length) onClose();
    },
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });
  const importFiles = async () => {
    setImporting(true);
    try {
      const dir = await chooseDirectory(t("library.importTitle"));
      if (!dir) return;
      const report = await ipc.importFolder(dir);
      toast.success(t("heldDownloads.imported", { added: report.added }), report.unmatched ? t("library.needsMatch", { count: report.unmatched }) : undefined);
      for (const queryKey of [queryKeys.heldDownloads, queryKeys.library, queryKeys.subscriptions]) void qc.invalidateQueries({ queryKey });
    } catch (e) {
      toast.error(t("library.scanFailed"), (e as AppError).message);
    } finally {
      setImporting(false);
    }
  };
  const go = (to: string) => {
    onClose();
    onNavigate(to);
  };
  const toggle = (id: number) =>
    setSkipped((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const allSelected = selected.length === selectable.length;

  return (
    <>
      <Dialog.Title className="text-base font-semibold mobile:text-[17px]">{t("heldDownloads.title")}</Dialog.Title>
      <Dialog.Description className="mt-1 text-[13px] leading-5 text-fg-muted mobile:text-sm">{t("heldDownloads.desc")}</Dialog.Description>
      <div className="mt-4">
        <Segmented
          block
          aria-label={t("heldDownloads.scope")}
          value={scope}
          onChange={setScope}
          options={[
            { value: "unwatched", label: t("heldDownloads.unwatched") },
            { value: "all", label: t("heldDownloads.all") },
          ]}
        />
      </div>

      {selectable.length > 0 && (
        <label className="mt-3 flex h-10 cursor-pointer items-center gap-3 px-2 text-[13px] text-fg-muted">
          <input
            type="checkbox"
            checked={allSelected}
            onChange={() => setSkipped(allSelected ? new Set(selectable.map((i) => i.id)) : new Set())}
            ref={(el) => {
              if (el) el.indeterminate = !allSelected && selected.length > 0;
            }}
            className="size-4 shrink-0 accent-[var(--accent)]"
          />
          {t("heldDownloads.selectAll", { count: selectable.length })}
        </label>
      )}
      <ul className="-mr-2 min-h-24 flex-1 overflow-y-auto pr-2">
        {plan.items.map((item) => (
          <Row key={item.id} item={item} scope={scope} doubled={plan.doubled} checked={!item.needsRange && !skipped.has(item.id)} onToggle={() => toggle(item.id)} onChoose={() => go(`/anime/${item.animeId}`)} />
        ))}
      </ul>

      <dl className="mt-4 flex flex-wrap gap-x-8 gap-y-3 rounded-lg bg-surface-3/60 px-4 py-3">
        <Figure label={t("heldDownloads.needed")} value={t("heldDownloads.neededValue", { size: formatBytes(bytes) })} warn={short > 0}>
          {t("heldDownloads.neededDetail", { shows: selected.length, count: episodes })}
        </Figure>
        <Figure label={t(plan.libraryFree != null ? "heldDownloads.freeDownload" : "heldDownloads.free")} value={formatBytes(plan.downloadFree)} />
        {plan.libraryFree != null && <Figure label={t("heldDownloads.freeLibrary")} value={formatBytes(plan.libraryFree)} />}
        {(plan.doubled || unknown > 0) && (
          <div className="w-full text-xs leading-[18px] text-fg-muted">
            {[plan.doubled && t("heldDownloads.doubled"), unknown > 0 && t("heldDownloads.unknownCount", { count: unknown })].filter(Boolean).join(" · ")}
          </div>
        )}
      </dl>
      {!plan.storageReady ? (
        <Warning action={t("heldDownloads.openSettings")} onAction={() => go("/settings")}>
          {t("heldDownloads.storage")}
        </Warning>
      ) : status?.enabledSites === 0 ? (
        <Warning action={t("heldDownloads.openSettings")} onAction={() => go("/settings")}>
          {t("heldDownloads.sites")}
        </Warning>
      ) : (
        short > 0 && <Warning>{t("heldDownloads.short", { size: formatBytes(short) })}</Warning>
      )}

      <div className={cn("mt-5 flex flex-wrap justify-end gap-2", sheetActionsOnMobile)}>
        <Button variant="ghost" onClick={onClose}>
          {t("heldDownloads.later")}
        </Button>
        <Button variant="outline" loading={importing} onClick={() => void importFiles()}>
          {!importing && <FolderInput />}
          {t("heldDownloads.import")}
        </Button>
        <Button variant="primary" loading={start.isPending} disabled={!selected.length || !plan.storageReady} onClick={() => start.mutate()}>
          {t("heldDownloads.start")}
        </Button>
      </div>
    </>
  );
}

function Row({ item, scope, doubled, checked, onToggle, onChoose }: { item: HeldItem; scope: Scope; doubled: boolean; checked: boolean; onToggle: () => void; onChoose: () => void }) {
  const { t } = useTranslation();
  const n = countOf(item, scope);
  const detail = item.needsRange
    ? t("heldDownloads.needsRange")
    : n == null
      ? t("heldDownloads.unknown")
      : n === 0
        ? t("heldDownloads.none")
        : t("heldDownloads.episodes", { count: n, size: formatBytes(n * item.episodeSize * (doubled ? 2 : 1)) });
  return (
    <li className="flex items-center gap-2">
      <label className={cn("flex min-w-0 flex-1 items-center gap-3 rounded-md px-2 py-1.5", !item.needsRange && "cursor-pointer hover:bg-surface-3")}>
        <input type="checkbox" checked={checked} disabled={item.needsRange} onChange={onToggle} className="size-4 shrink-0 accent-[var(--accent)]" />
        <Cover src={item.cover} alt="" className="aspect-[2/3] w-9 shrink-0 rounded" />
        <span className="min-w-0 flex-1">
          <span className="block truncate text-[13.5px] font-medium mobile:text-[15px]">{item.name}</span>
          <span className="block text-xs leading-[18px] text-fg-muted">{detail}</span>
          {item.customFeed && <span className="block text-xs leading-[18px] text-warning">{t("heldDownloads.customFeed")}</span>}
        </span>
      </label>
      {item.needsRange && (
        <Button variant="ghost" size="sm" onClick={onChoose}>
          {t("heldDownloads.chooseRange")}
        </Button>
      )}
    </li>
  );
}

function Figure({ label, value, warn, children }: { label: string; value: string; warn?: boolean; children?: ReactNode }) {
  return (
    <div className="min-w-32">
      <dt className="text-xs text-fg-muted">{label}</dt>
      <dd className={cn("text-lg leading-7 font-bold tabular-nums", warn && "text-danger")}>{value}</dd>
      {children && <dd className="text-xs text-fg-muted tabular-nums">{children}</dd>}
    </div>
  );
}

function Warning({ children, action, onAction }: { children: ReactNode; action?: string; onAction?: () => void }) {
  return (
    <div role="alert" className="mt-3 flex items-start gap-2 text-[13px] leading-5 text-warning">
      <TriangleAlert aria-hidden className="mt-0.5 size-4 shrink-0" />
      <span className="min-w-0 flex-1">{children}</span>
      {action && (
        <button type="button" onClick={onAction} className="shrink-0 font-medium text-accent hover:underline">
          {action}
        </button>
      )}
    </div>
  );
}
