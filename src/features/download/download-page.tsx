import { useEffect, useMemo, useState } from "react";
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

  const count = (f: Filter) => entries.filter((x) => (f === "done" ? isDone(x.task) : !isDone(x.task))).length;

  return (
    <Page title={t("pages.download.title")} subtitle={o ? <EngineStatus overview={o} /> : undefined}>
      {query.isPending ? (
        <DownloadSkeleton />
      ) : query.isError ? (
        <ErrorState message={query.error.message} onRetry={() => void query.refetch()} />
      ) : (
        <div className="flex flex-1 flex-col gap-6">
          <StatCards overview={query.data} updatedAt={query.dataUpdatedAt} />
          <div role="tablist" aria-label={t("pages.download.title")} className="inline-flex self-start rounded-lg bg-surface-3 p-0.5">
            {(["active", "done"] as const).map((f) => (
              <button
                key={f}
                role="tab"
                aria-selected={filter === f}
                onClick={() => setFilter(f)}
                className={cn(
                  "flex h-8 cursor-pointer items-center gap-1.5 rounded-md px-3.5 text-[13px] font-medium text-fg-muted transition-colors hover:text-fg",
                  filter === f && "bg-surface-2 text-fg shadow-card",
                )}
              >
                {t(`download.filter.${f}`)}
                <span className="text-xs text-fg-subtle tabular-nums">{count(f)}</span>
              </button>
            ))}
          </div>
          {list.length === 0 ? (
            <EmptyState illustration={filter === "active" ? "download" : undefined} icon={Download} title={filter === "active" ? t("pages.download.emptyTitle") : t("download.noneDone")} description={filter === "active" ? t("pages.download.emptyDesc") : undefined} />
          ) : (
            <ul className="flex flex-col gap-3">
              {list.map((e) => (e.sources.length > 1 ? <GroupRow key={e.task.id} primary={e.task} sources={e.sources} /> : <TaskRow key={e.task.id} task={e.task} />))}
            </ul>
          )}
        </div>
      )}
    </Page>
  );
}

/** 顶部四张统计卡：下载速度（带最近一分钟的走势）、上传速度、剩余空间、BT 端口 */
function StatCards({ overview: o, updatedAt }: { overview: DownloadOverview; updatedAt: number }) {
  const { t } = useTranslation();
  // 每秒刷新一次，记下最近 60 个下载速度画走势线（数据没变时 react-query 返回同一个对象，所以按刷新时刻记）
  const [history, setHistory] = useState<number[]>([]);
  const speed = o.downloadSpeed;
  useEffect(() => setHistory((h) => [...h, speed].slice(-60)), [updatedAt, speed]);
  const seeding = o.tasks.filter((x) => x.state === "seeding").length;
  const card = "flex min-w-0 flex-col gap-1.5 rounded-xl bg-surface-2 px-4 py-3.5 shadow-card";
  const head = "flex items-center gap-1.5 text-xs text-fg-muted";
  const big = "text-[22px] leading-tight font-bold tabular-nums";
  return (
    <div className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-4">
      <div className={card}>
        <span className={head}>
          <ArrowDown className="size-3.5" />
          {t("download.stat.down")}
        </span>
        <div className="flex items-end justify-between gap-2">
          <span className={big}>{formatSpeed(o.downloadSpeed)}</span>
          <Sparkline values={history} />
        </div>
      </div>
      <div className={card}>
        <span className={head}>
          <ArrowUp className="size-3.5" />
          {t("download.stat.up")}
        </span>
        <span className={big}>{formatSpeed(o.uploadSpeed)}</span>
        <span className="text-xs text-fg-subtle">{seeding ? t("download.stat.seeding", { count: seeding }) : t("download.stat.noSeeding")}</span>
      </div>
      <div className={card}>
        <span className={head}>
          <HardDrive className="size-3.5" />
          {t("download.stat.free")}
        </span>
        <span className={big}>{o.freeSpace != null ? formatBytes(o.freeSpace) : "—"}</span>
      </div>
      <PortCard overview={o} className={card} head={head} big={big} />
    </div>
  );
}

/** 下载速度走势：只画线和淡色填充，不画坐标 */
function Sparkline({ values }: { values: number[] }) {
  if (values.length < 2) return null;
  const w = 96;
  const h = 28;
  const max = Math.max(...values, 1);
  const pts = values.map((v, i) => [(i / (values.length - 1)) * w, h - 2 - (v / max) * (h - 4)] as const);
  const line = pts.map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)} ${y.toFixed(1)}`).join(" ");
  return (
    <svg aria-hidden width={w} height={h} viewBox={`0 0 ${w} ${h}`} className="shrink-0 text-accent">
      <path d={`${line} L${w} ${h} L0 ${h} Z`} fill="currentColor" opacity={0.12} />
      <path d={line} fill="none" stroke="currentColor" strokeWidth={1.6} strokeLinejoin="round" strokeLinecap="round" />
    </svg>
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
function PortCard({ overview, className, head, big }: { overview: DownloadOverview; className: string; head: string; big: string }) {
  const { t } = useTranslation();
  const n = overview.network;
  const failed = !!n && (!!n.listenError || n.listenPort === 0);
  const details = n
    ? [
        failed ? t("download.port.listenFailed", { reason: n.listenError ?? "" }) : t("download.port.listening", { port: n.listenPort }),
        mappingLine(n, t),
        n.reachable ? t("download.port.reachableHint") : t("download.port.unreachableHint"),
        n.portLocked ? t("download.port.locked") : null,
      ].filter(Boolean)
    : [];
  const status = !n ? null : failed ? t("download.port.failed") : n.reachable ? t("download.stat.reachable") : t("download.stat.unreachable");
  const body = (
    <div className={cn(className, n && "cursor-help")} role="status" tabIndex={n ? 0 : undefined}>
      <span className={head}>
        <Globe className="size-3.5" />
        {t("download.stat.port")}
      </span>
      <span className={big}>{n && !failed ? n.listenPort : "—"}</span>
      {status && (
        <span className={cn("flex items-center gap-1.5 text-xs font-medium", failed ? "text-warning" : n!.reachable ? "text-success" : "text-fg-subtle")}>
          <span aria-hidden className={cn("size-[7px] rounded-full", failed ? "bg-warning" : n!.reachable ? "bg-success" : "bg-fg-subtle")} />
          {status}
        </span>
      )}
    </div>
  );
  if (!n) return body;
  return (
    <Tooltip side="bottom" content={<span className="block max-w-80 whitespace-pre-line break-all">{details.join("\n")}</span>}>
      {body}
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
      <div className="mb-6 grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-4">
        {Array.from({ length: 4 }, (_, i) => (
          <Skeleton key={i} className="h-[92px] rounded-xl" />
        ))}
      </div>
      <Skeleton className="mb-6 h-9 w-44 rounded-lg" />
      <div className="flex flex-col gap-3">
        {Array.from({ length: 4 }, (_, i) => (
          <Skeleton key={i} className="h-[90px] rounded-xl" />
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
    <li className="flex animate-fade-in items-start gap-4 rounded-xl bg-surface-2 py-3.5 pr-3 pl-4 shadow-card transition-shadow hover:shadow-pop">
      <Cover src={primary.cover} alt={title} className="h-[62px] w-11 shrink-0 rounded-md" />
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-center gap-2.5">
          <p className="truncate text-[15px] font-semibold">{title}</p>
          <StatePill
            tone={running ? "active" : "muted"}
            title={parked ? t("download.parkedHint") : undefined}
            label={running ? t("download.state.parallel") : parked ? t("download.state.parked") : paused ? t("download.state.paused") : t("download.state.queued")}
          />
          <span className="ml-auto shrink-0 text-xs whitespace-nowrap text-fg-muted tabular-nums">{stats.join(" · ")}</span>
        </div>
        <Progress value={best} tone={running ? "accent" : "muted"} className="mt-1.5" />
        <p className="mt-1.5 truncate text-xs text-fg-subtle">{t("download.parallelHint")}</p>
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
  ].filter(Boolean);

  const main = stats;
  const extra = peerStats(task, t);
  const message = task.organizeError ? t("download.organizeFailed", { reason: task.organizeError }) : (task.error ?? hint ?? task.organizeNote ?? task.title);

  return (
    <li className="flex animate-fade-in items-center gap-4 rounded-xl bg-surface-2 py-3.5 pr-3 pl-4 shadow-card transition-shadow hover:shadow-pop">
      <Cover src={task.cover} alt={title} className="h-[62px] w-11 shrink-0 rounded-md" />
      <div className="flex min-w-0 flex-1 flex-col gap-1.5">
        <div className="flex min-w-0 items-center gap-2.5">
          <p className="truncate text-[15px] font-semibold">{title}</p>
          <StatePill tone={pillTone(task, failed, waiting, parked)} label={stateLabel} />
          <span className="ml-auto shrink-0 text-xs whitespace-nowrap text-fg-muted tabular-nums">{main.join(" · ")}</span>
        </div>
        <Progress value={task.progress} tone={tone} />
        <div className="flex min-w-0 items-center gap-3 text-xs">
          <p
            data-selectable
            className={cn("min-w-0 flex-1 truncate", failed ? "font-medium text-danger" : task.organizeError ? "text-warning" : "text-fg-subtle")}
            title={task.organizeError ?? task.error ?? hint ?? task.organizeNote ?? task.title}
          >
            {message}
          </p>
          {extra.length > 0 && (
            <span className="shrink-0 text-fg-subtle tabular-nums" title={trackerTitle(task)}>
              {extra.join(" · ")}
            </span>
          )}
        </div>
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

type PillTone = "active" | "muted" | "danger" | "success";

function pillTone(task: DownloadTask, failed: boolean, waiting: boolean, parked: boolean): PillTone {
  if (failed) return "danger";
  if (isDone(task)) return "success";
  if (task.superseded || task.state === "paused" || task.state === "queued" || waiting || parked) return "muted";
  return "active";
}

/** 任务状态胶囊：进行中的带主题色圆点，出错红色，完成 / 做种绿色，其余灰色 */
function StatePill({ tone, label, title }: { tone: PillTone; label: string; title?: string }) {
  return (
    <span
      title={title}
      className={cn(
        "flex h-[22px] shrink-0 items-center gap-1.5 rounded-full px-2 text-xs font-semibold whitespace-nowrap",
        tone === "active" && "bg-surface-3 text-fg",
        tone === "muted" && "bg-surface-3 text-fg-muted",
        tone === "danger" && "bg-danger-soft text-danger",
        tone === "success" && "bg-success/12 text-success",
      )}
    >
      {tone === "active" && <span aria-hidden className="size-1.5 rounded-full bg-accent" />}
      {label}
    </span>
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
