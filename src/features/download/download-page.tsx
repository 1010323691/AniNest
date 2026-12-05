import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, ArrowDown, ArrowUp, Download, Globe, HardDrive, Pause, Pin, Play, RotateCcw, RotateCw, Trash2 } from "lucide-react";
import { AlertDialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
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

/** 列表条目：普通任务，或下载停滞后并行下载的一组来源（主任务在前，其余按加入先后） */
interface Entry {
  task: DownloadTask;
  sources: DownloadTask[];
}

/** 把并行下载的来源并入它的主任务，合成一个级联条目；主任务还没建立的来源单独显示 */
function toEntries(tasks: DownloadTask[]): Entry[] {
  const ids = new Set(tasks.map((t) => t.id));
  const racers = new Map<number, DownloadTask[]>();
  for (const t of tasks) {
    if (t.raceWith != null && ids.has(t.raceWith)) racers.set(t.raceWith, [...(racers.get(t.raceWith) ?? []), t]);
  }
  return tasks
    .filter((t) => t.raceWith == null || !ids.has(t.raceWith))
    .map((t) => {
      const others = racers.get(t.id);
      return { task: t, sources: others ? [t, ...others].sort((a, b) => a.id - b.id) : [] };
    });
}

export function DownloadPage() {
  const { t } = useTranslation();
  const [filter, setFilter] = useState<Filter>("active");
  const query = useQuery<DownloadOverview, AppError>({ queryKey: queryKeys.downloads, queryFn: ipc.getDownloads, refetchInterval: 1000 });

  const entries = useMemo(() => toEntries(query.data?.tasks ?? []), [query.data]);
  const list = useMemo(() => entries.filter((x) => (filter === "done" ? isDone(x.task) : !isDone(x.task))), [entries, filter]);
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
            <PortStatus overview={o} />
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
                {t(`download.filter.${f}`)} {entries.filter((x) => (f === "done" ? isDone(x.task) : !isDone(x.task))).length || ""}
              </Chip>
            ))}
          </div>
          {list.length === 0 ? (
            <EmptyState illustration={filter === "active" ? "download" : undefined} icon={Download} title={filter === "active" ? t("pages.download.emptyTitle") : t("download.noneDone")} description={filter === "active" ? t("pages.download.emptyDesc") : undefined} />
          ) : (
            <ul className="flex flex-col gap-2">
              {list.map((e) => (e.sources.length > 1 ? <GroupRow key={e.task.id} primary={e.task} sources={e.sources} /> : <TaskRow key={e.task.id} task={e.task} />))}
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

/** BT 端口与连通性：收到过外部主动连接即视为可从外网访问；详情（UPnP 映射、监听错误）悬停查看。 */
function PortStatus({ overview }: { overview: DownloadOverview }) {
  const { t } = useTranslation();
  const n = overview.network;
  if (!n) return null;
  const failed = !!n.listenError || n.listenPort === 0;
  const details = [
    failed ? t("download.port.listenFailed", { reason: n.listenError ?? "" }) : t("download.port.listening", { port: n.listenPort }),
    mappingLine(n, t),
    n.reachable ? t("download.port.reachableHint") : t("download.port.unreachableHint"),
    n.portLocked ? t("download.port.locked") : null,
  ].filter(Boolean);
  return (
    <Tooltip side="bottom" content={<span className="block max-w-80 whitespace-pre-line break-all">{details.join("\n")}</span>}>
      <span role="status" tabIndex={0} className={cn("flex cursor-help items-center gap-1", failed ? "text-warning" : n.reachable ? "text-success" : undefined)}>
        <Globe className="size-3.5" />
        {failed ? t("download.port.failed") : t(n.reachable ? "download.port.reachable" : "download.port.unknown", { port: n.listenPort })}
      </span>
    </Tooltip>
  );
}

/** 路由器映射说明：已映射就显示外部端口；外网已能连进来时映射失败无关紧要，不再显示；Docker 下容器拿不到路由器，改为提示手动转发。 */
function mappingLine(n: NonNullable<DownloadOverview["network"]>, t: TFunction): string | null {
  if (n.mappedPort) return t("download.port.mapped", { port: n.mappedPort });
  if (n.reachable || !n.mappingError) return null;
  return n.portLocked ? t("download.port.dockerMapping", { port: n.listenPort }) : t("download.port.mappingFailed", { reason: n.mappingError });
}

/** 连接与做种信息：下载中显示做种者 / 连接数，做种中显示分享率；tracker 失败时提示 */
function peerStats(task: DownloadTask, t: TFunction): string[] {
  const p = task.peers;
  if (!p) return [];
  const out: string[] = [];
  if (task.state === "downloading" && !task.queued) {
    out.push(p.swarmSeeds != null ? t("download.peers.seedsSwarm", { n: p.seeds, total: p.swarmSeeds }) : t("download.peers.seeds", { n: p.seeds }));
    out.push(t("download.peers.connections", { n: p.peers }));
  }
  if (task.state === "seeding" || task.state === "completed") {
    out.push(t("download.peers.ratio", { ratio: (task.ratio ?? 0).toFixed(2) }));
    if (task.state === "seeding") out.push(t("download.peers.connections", { n: p.peers }));
  }
  if (task.state === "downloading" || task.state === "seeding") {
    out.push(p.tracker.state === "working" ? t("download.peers.trackerOk") : p.tracker.state === "error" ? t("download.peers.trackerError") : t("download.peers.dhtOnly"));
  }
  return out;
}

const trackerTitle = (task: DownloadTask) => (task.peers?.tracker.state === "error" ? task.peers.tracker.message : task.peers?.tracker.state === "working" ? task.peers.tracker.url : undefined);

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

function useTaskAction() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  return useMutation<void, AppError, () => Promise<void>>({
    mutationFn: (fn) => fn(),
    onSettled: () => void qc.invalidateQueries({ queryKey: queryKeys.downloads }),
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });
}

const entryTitle = (task: DownloadTask, t: TFunction) =>
  task.animeTitle ? `${task.animeTitle}${task.episode != null ? ` · ${t("anime.episodeN", { n: task.episode })}` : ""}` : task.title;

/** 单个来源在组内的状态：内核排队中、尚未提交给内核的都算等待 */
function sourceState(task: DownloadTask): "downloading" | "parked" | "queued" | "paused" | "error" | "done" {
  if (isDone(task)) return "done";
  if (task.state === "error") return "error";
  if (task.state === "paused") return "paused";
  if (task.state === "queued" || task.queued) return "queued";
  if (task.parked) return "parked";
  return "downloading";
}

/**
 * 下载停滞后两个来源并行下载的一集：整体进度取较快的来源，下面逐个列出来源的进度、速度与状态。
 * 暂停 / 继续 / 删除作用于整组；单个来源可「只保留此来源」。
 */
function GroupRow({ primary, sources }: { primary: DownloadTask; sources: DownloadTask[] }) {
  const { t } = useTranslation();
  const act = useTaskAction();
  const title = entryTitle(primary, t);
  const states = sources.map(sourceState);
  const running = states.includes("downloading");
  // 来源都在等待资源时也能暂停
  const parked = !running && states.includes("parked");
  const paused = !running && !parked && states.some((s) => s === "paused");
  const best = Math.max(...sources.map((s) => s.progress));
  const speed = sources.reduce((n, s) => n + (["downloading", "parked"].includes(sourceState(s)) ? s.dlSpeed : 0), 0);
  const stats = [`${Math.floor(best * 100)}%`, speed > 0 ? formatSpeed(speed) : null, t("download.sourceCount", { count: sources.length })].filter(Boolean);

  return (
    <li className="flex animate-fade-in items-start gap-4 rounded-xl border border-border bg-surface-2 p-3 pr-4 shadow-card">
      <Cover src={primary.cover} alt={title} className="h-16 w-11 shrink-0 rounded-md" />
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline justify-between gap-4">
          <p className="truncate text-[14px] font-medium">{title}</p>
          <span className="shrink-0 text-xs text-fg-muted" title={parked ? t("download.parkedHint") : undefined}>
            {running ? t("download.state.parallel") : parked ? t("download.state.parked") : paused ? t("download.state.paused") : t("download.state.queued")}
          </span>
        </div>
        <p className="mt-0.5 truncate text-xs text-fg-subtle">{t("download.parallelHint")}</p>
        <Progress value={best} tone={running ? "accent" : "muted"} className="mt-2.5" />
        <p className="mt-1.5 text-xs text-fg-muted tabular-nums">{stats.join(" · ")}</p>
        <ul className="mt-2.5 flex flex-col gap-2 border-l-2 border-border pl-3">
          {sources.map((s, i) => (
            <SourceLine key={s.id} task={s} index={i + 1} onKeep={() => act.mutate(() => ipc.keepDownloadSource(s.id))} />
          ))}
        </ul>
      </div>
      {/* 与普通条目相同的四个槽位，按钮位置不随状态变化 */}
      <div className="flex shrink-0 items-center gap-1 self-center">
        <span aria-hidden className="size-9" />
        {running || parked ? (
          <IconAction label={t("download.pause")} onClick={() => act.mutate(() => ipc.pauseDownload(primary.id))}>
            <Pause />
          </IconAction>
        ) : paused ? (
          <IconAction label={t("download.resume")} onClick={() => act.mutate(() => ipc.resumeDownload(primary.id))}>
            <Play />
          </IconAction>
        ) : (
          <span aria-hidden className="size-9" />
        )}
        <ResetSlot task={primary} />
        <RemoveDialog onConfirm={(deleteFiles) => act.mutate(() => ipc.removeDownload(primary.id, deleteFiles))} />
      </div>
    </li>
  );
}

function SourceLine({ task, index, onKeep }: { task: DownloadTask; index: number; onKeep: () => void }) {
  const { t } = useTranslation();
  const state = sourceState(task);
  const stats = [
    `${Math.floor(task.progress * 100)}%`,
    task.size ? `${formatBytes(task.downloaded)} / ${formatBytes(task.size)}` : null,
    state === "downloading" || (state === "parked" && task.dlSpeed > 0) ? formatSpeed(task.dlSpeed) : null,
    state === "downloading" && task.eta ? t("download.eta", { time: formatDuration(task.eta) }) : null,
  ].filter(Boolean);
  return (
    <li className="flex items-center gap-2">
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline justify-between gap-3 text-xs">
          <p data-selectable className="truncate text-fg-subtle" title={task.error ?? task.title}>
            <span className="mr-1.5 font-medium text-fg-muted">{t("download.sourceN", { n: index })}</span>
            {task.title}
          </p>
          <span className={cn("shrink-0", state === "error" ? "text-danger" : "text-fg-muted")} title={state === "parked" ? t("download.parkedHint") : undefined}>
            {t(`download.sourceState.${state}`)}
          </span>
        </div>
        {task.error && (
          <p className={cn("mt-0.5 truncate text-[11px]", state === "error" ? "text-danger" : "text-warning")} title={task.error}>
            {task.error}
          </p>
        )}
        <Progress value={task.progress} tone={state === "error" ? "danger" : state === "downloading" ? "accent" : "muted"} className="mt-1.5 h-1" />
        <p className="mt-1 text-[11px] text-fg-muted tabular-nums">{stats.join(" · ")}</p>
      </div>
      <ConfirmDialog
        title={t("download.keepSourceTitle")}
        description={t("download.keepSourceDesc")}
        confirmLabel={t("download.keepSource")}
        onConfirm={onKeep}
        trigger={
          <span>
            <IconAction label={t("download.keepSource")} onClick={() => {}}>
              <Pin />
            </IconAction>
          </span>
        }
      />
    </li>
  );
}

function TaskRow({ task }: { task: DownloadTask }) {
  const { t } = useTranslation();
  const act = useTaskAction();

  const title = entryTitle(task, t);
  const failed = task.state === "error" && !task.superseded;
  // 已提交给内核、但超出同时下载数在排队等待
  const waiting = task.state === "downloading" && task.queued;
  // 长时间没有进度，已让出名额给后面的任务，后台继续找资源
  const parked = task.state === "downloading" && !waiting && task.parked && !task.racing;
  const stateLabel = task.superseded
    ? t("download.state.superseded")
    : task.racing && !isDone(task)
      ? t("download.state.racing")
      : waiting
        ? t("download.state.queued")
        : parked
          ? t("download.state.parked")
          : t(`download.state.${task.state}`);
  const hint = task.racing ? t("download.racingHint") : parked ? t("download.parkedHint") : null;
  const tone = failed ? "danger" : task.superseded ? "muted" : isDone(task) ? "success" : task.state === "paused" || task.state === "queued" || waiting || parked ? "muted" : "accent";
  const stats = [
    `${Math.floor(task.progress * 100)}%`,
    task.size ? `${formatBytes(task.downloaded)} / ${formatBytes(task.size)}` : null,
    task.state === "downloading" && !waiting && task.dlSpeed > 0 ? formatSpeed(task.dlSpeed) : null,
    task.state === "downloading" && !waiting && !parked && task.eta ? t("download.eta", { time: formatDuration(task.eta) }) : null,
    task.state === "seeding" && task.upSpeed > 0 ? `↑ ${formatSpeed(task.upSpeed)}` : null,
    ...peerStats(task, t),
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
        <p className="mt-1.5 truncate text-xs text-fg-muted tabular-nums" title={trackerTitle(task)}>
          {stats.join(" · ")}
        </p>
      </div>
      {/* 操作区固定四个槽位（重试 / 暂停或继续 / 重置导入 / 删除），按钮出现或消失时不改变行内宽度 */}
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
        ) : task.state === "completed" && task.peers ? (
          // 已下载完、做种已暂停（手动暂停、「完成后不做种」或达到做种上限）：可以继续做种；下载副本已删除的不在内核中，不能继续
          <IconAction label={t("download.resumeSeeding")} onClick={() => act.mutate(() => ipc.resumeDownload(task.id))}>
            <Play />
          </IconAction>
        ) : (
          <span aria-hidden className="size-9" />
        )}
        <ResetSlot task={task} />
        <RemoveDialog onConfirm={(deleteFiles) => act.mutate(() => ipc.removeDownload(task.id, deleteFiles))} />
      </div>
    </li>
  );
}

/** 「重置导入」槽位：订阅下载的单集、尚未完成时可用，否则占位，保持各行按钮位置一致 */
function ResetSlot({ task }: { task: DownloadTask }) {
  const { t } = useTranslation();
  const act = useTaskAction();
  if (!task.resettable || isDone(task)) return <span aria-hidden className="size-9" />;
  return (
    <ConfirmDialog
      title={t("download.resetTitle")}
      description={t("download.resetDesc")}
      confirmLabel={t("download.reset")}
      danger
      onConfirm={() => act.mutate(() => ipc.resetDownloadEpisode(task.id))}
      trigger={
        <span>
          <IconAction label={t("download.reset")} onClick={() => {}}>
            <RotateCcw />
          </IconAction>
        </span>
      }
    />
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
