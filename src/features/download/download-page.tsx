import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, ArrowDown, ArrowUp, Download, HardDrive, Pause, Pin, Play, RotateCw, Trash2 } from "lucide-react";
import { AlertDialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import { Page } from "@/components/page";
import { Cover } from "@/components/anime/cover";
import { EmptyState } from "@/components/feedback/empty-state";
import { ErrorState } from "@/components/feedback/error-state";
import { Button } from "@/components/ui/button";
import { Chip } from "@/components/ui/chip";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { Progress } from "@/components/ui/progress";
import { Skeleton } from "@/components/ui/skeleton";
import { Tooltip } from "@/components/ui/tooltip";
import { formatBytes, formatDuration, formatSpeed } from "@/lib/format";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { DownloadOverview, DownloadTask } from "@/types/library";
import { cn } from "@/lib/utils";

type Filter = "active" | "done";
const isDone = (t: DownloadTask) => t.state === "seeding" || t.state === "completed";

export function DownloadPage() {
  const { t } = useTranslation();
  const [filter, setFilter] = useState<Filter>("active");
  const query = useQuery<DownloadOverview, AppError>({ queryKey: queryKeys.downloads, queryFn: ipc.getDownloads, refetchInterval: 5000 });

  const list = useMemo(() => (query.data?.tasks ?? []).filter((x) => (filter === "done" ? isDone(x) : !isDone(x))), [query.data, filter]);
  const o = query.data;

  return (
    <Page
      title={t("pages.download.title")}
      subtitle={
        o ? (
          <span className="flex items-center gap-4 tabular-nums">
            <span className="flex items-center gap-1">
              <ArrowDown className="size-3.5" />
              {formatSpeed(o.downloadSpeed)}
            </span>
            <span className="flex items-center gap-1">
              <ArrowUp className="size-3.5" />
              {formatSpeed(o.uploadSpeed)}
            </span>
            {o.freeSpace != null && (
              <span className="flex items-center gap-1">
                <HardDrive className="size-3.5" />
                {t("download.free", { size: formatBytes(o.freeSpace) })}
              </span>
            )}
            <EngineStatus overview={o} />
          </span>
        ) : (
          t("pages.download.subtitle")
        )
      }
    >
      {query.isPending ? (
        <DownloadSkeleton />
      ) : query.isError ? (
        <ErrorState message={query.error.message} onRetry={() => void query.refetch()} />
      ) : (
        <div className="flex flex-1 flex-col">
          <div className="mb-5 flex gap-2">
            {(["active", "done"] as const).map((f) => (
              <Chip key={f} active={filter === f} onClick={() => setFilter(f)}>
                {t(`download.filter.${f}`)} {query.data.tasks.filter((x) => (f === "done" ? isDone(x) : !isDone(x))).length || ""}
              </Chip>
            ))}
          </div>
          {list.length === 0 ? (
            <EmptyState illustration={filter === "active" ? "download" : undefined} icon={Download} title={filter === "active" ? t("pages.download.emptyTitle") : t("download.noneDone")} description={filter === "active" ? t("pages.download.emptyDesc") : undefined} />
          ) : (
            <ul className="flex flex-col gap-2">
              {list.map((task) => (
                <TaskRow key={task.id} task={task} />
              ))}
            </ul>
          )}
        </div>
      )}
    </Page>
  );
}

/** 内核状态放在标题下的统计行内，原位出现，详情悬停查看，不插入横幅推挤任务列表。 */
function EngineStatus({ overview }: { overview: DownloadOverview }) {
  const { t } = useTranslation();
  const e = overview.engine;
  if (e.state === "running") return null;
  const msg = e.state === "unavailable" ? e.reason : e.message;
  return (
    <Tooltip side="bottom" content={<span className="block max-w-80 break-all">{msg}</span>}>
      <span role="status" tabIndex={0} className="flex cursor-help items-center gap-1 rounded-md bg-warning/10 px-1.5 text-warning">
        <AlertTriangle className="size-3.5" />
        {t("download.engineUnavailable")}
      </span>
    </Tooltip>
  );
}

/** 与真实布局同尺寸的骨架：筛选条 + 任务行。 */
function DownloadSkeleton() {
  return (
    <div className="flex flex-col">
      <div className="mb-5 flex gap-2">
        <Skeleton className="h-8 w-20 rounded-full" />
        <Skeleton className="h-8 w-20 rounded-full" />
      </div>
      <div className="flex flex-col gap-2">
        {Array.from({ length: 4 }, (_, i) => (
          <Skeleton key={i} className="h-[104px] rounded-xl" />
        ))}
      </div>
    </div>
  );
}

function TaskRow({ task }: { task: DownloadTask }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const act = useMutation<void, AppError, () => Promise<void>>({
    mutationFn: (fn) => fn(),
    onSettled: () => void qc.invalidateQueries({ queryKey: queryKeys.downloads }),
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });

  const title = task.animeTitle ? `${task.animeTitle}${task.episode != null ? ` · ${t("anime.episodeN", { n: task.episode })}` : ""}` : task.title;
  const failed = task.state === "error" && !task.superseded;
  // 已提交给内核、但超出同时下载数在排队等待
  const waiting = task.state === "downloading" && task.queued;
  const stateLabel = task.superseded
    ? t("download.state.superseded")
    : task.racing && !isDone(task)
      ? t("download.state.racing")
      : waiting
        ? t("download.state.queued")
        : t(`download.state.${task.state}`);
  const hint = task.racing ? t("download.racingHint") : null;
  const tone = failed ? "danger" : task.superseded ? "muted" : isDone(task) ? "success" : task.state === "paused" || task.state === "queued" || waiting ? "muted" : "accent";
  const stats = [
    `${Math.floor(task.progress * 100)}%`,
    task.size ? `${formatBytes(task.downloaded)} / ${formatBytes(task.size)}` : null,
    task.state === "downloading" && !waiting && task.dlSpeed > 0 ? formatSpeed(task.dlSpeed) : null,
    task.state === "downloading" && !waiting && task.eta ? t("download.eta", { time: formatDuration(task.eta) }) : null,
  ].filter(Boolean);

  return (
    <li className="flex animate-fade-in items-center gap-4 rounded-xl border border-border bg-surface-2 p-3 pr-4 shadow-card">
      <Cover src={task.cover} alt={title} className="h-16 w-11 shrink-0 rounded-md" />
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline justify-between gap-4">
          <p className="truncate text-[14px] font-medium">{title}</p>
          <span className={cn("shrink-0 text-xs", failed ? "text-danger" : "text-fg-muted")}>{stateLabel}</span>
        </div>
        <p
          data-selectable
          className={cn("mt-0.5 truncate text-xs", task.organizeError ? "text-warning" : "text-fg-subtle")}
          title={task.organizeError ?? task.error ?? hint ?? task.organizeNote ?? task.title}
        >
          {task.organizeError ? t("download.organizeFailed", { reason: task.organizeError }) : (task.error ?? hint ?? task.organizeNote ?? task.title)}
        </p>
        <Progress value={task.progress} tone={tone} className="mt-2.5" />
        <p className="mt-1.5 text-xs text-fg-muted tabular-nums">{stats.join(" · ")}</p>
      </div>
      {/* 操作区固定三个槽位（重试 / 暂停或继续 / 删除），按钮出现或消失时不改变行内宽度 */}
      <div className="flex shrink-0 items-center gap-1">
        {task.superseded ? (
          // 改回已换源的版本会取消自动换上的版本并删除它已下载的部分：先确认
          <ConfirmDialog
            title={t("download.revertTitle")}
            description={t("download.revertDesc")}
            confirmLabel={t("download.revert")}
            onConfirm={() => act.mutate(() => ipc.retryDownload(task.id))}
            trigger={
              <span>
                <IconAction label={t("download.revert")} onClick={() => {}}>
                  <RotateCw />
                </IconAction>
              </span>
            }
          />
        ) : task.racing ? (
          // 换源后仍在并行下载的原版本：保留它会取消自动换上的版本并删除它已下载的部分，先确认
          <ConfirmDialog
            title={t("download.keepTitle")}
            description={t("download.keepDesc")}
            confirmLabel={t("download.keep")}
            onConfirm={() => act.mutate(() => ipc.retryDownload(task.id))}
            trigger={
              <span>
                <IconAction label={t("download.keep")} onClick={() => {}}>
                  <Pin />
                </IconAction>
              </span>
            }
          />
        ) : task.state === "error" || task.organizeError ? (
          <IconAction label={t("download.retry")} onClick={() => act.mutate(() => ipc.retryDownload(task.id))}>
            <RotateCw />
          </IconAction>
        ) : (
          <span aria-hidden className="size-9" />
        )}
        {task.state === "downloading" || task.state === "seeding" ? (
          <IconAction label={t("download.pause")} onClick={() => act.mutate(() => ipc.pauseDownload(task.id))}>
            <Pause />
          </IconAction>
        ) : task.state === "paused" ? (
          <IconAction label={t("download.resume")} onClick={() => act.mutate(() => ipc.resumeDownload(task.id))}>
            <Play />
          </IconAction>
        ) : task.state === "completed" ? (
          // 已下载完、做种已暂停（手动暂停或「完成后不做种」）：可以继续做种
          <IconAction label={t("download.resumeSeeding")} onClick={() => act.mutate(() => ipc.resumeDownload(task.id))}>
            <Play />
          </IconAction>
        ) : (
          <span aria-hidden className="size-9" />
        )}
        <RemoveDialog onConfirm={(deleteFiles) => act.mutate(() => ipc.removeDownload(task.id, deleteFiles))} />
      </div>
    </li>
  );
}

function IconAction({ label, onClick, children }: { label: string; onClick: () => void; children: React.ReactNode }) {
  return (
    <Tooltip content={label} side="top">
      <Button variant="ghost" size="icon" aria-label={label} onClick={onClick}>
        {children}
      </Button>
    </Tooltip>
  );
}

function RemoveDialog({ onConfirm }: { onConfirm: (deleteFiles: boolean) => void }) {
  const { t } = useTranslation();
  const [deleteFiles, setDeleteFiles] = useState(false);
  return (
    <AlertDialog.Root onOpenChange={(o) => o && setDeleteFiles(false)}>
      <Tooltip content={t("download.remove")} side="top">
        <AlertDialog.Trigger asChild>
          <Button variant="ghost" size="icon" aria-label={t("download.remove")} className="hover:text-danger">
            <Trash2 />
          </Button>
        </AlertDialog.Trigger>
      </Tooltip>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <AlertDialog.Content className="fixed top-1/2 left-1/2 z-50 w-[min(440px,90vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop">
          <AlertDialog.Title className="text-base font-semibold">{t("download.removeTitle")}</AlertDialog.Title>
          <AlertDialog.Description className="mt-2 text-[13px] text-fg-muted">{t("download.removeDesc")}</AlertDialog.Description>
          <label className="mt-4 flex cursor-pointer items-center gap-2.5 text-[13px]">
            <input type="checkbox" checked={deleteFiles} onChange={(e) => setDeleteFiles(e.target.checked)} className="size-4 accent-[var(--danger)]" />
            {t("download.removeFiles")}
          </label>
          <div className="mt-6 flex justify-end gap-2">
            <AlertDialog.Cancel asChild>
              <Button variant="ghost">{t("common.cancel")}</Button>
            </AlertDialog.Cancel>
            <AlertDialog.Action asChild>
              <Button variant="danger" onClick={() => onConfirm(deleteFiles)}>
                {t("download.remove")}
              </Button>
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
