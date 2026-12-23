import { useWatchStatus } from "@/hooks/useWatchMode";
import { useEffect, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, ArrowDown, ArrowUp, Download, ExternalLink, Globe, HardDrive, MoreHorizontal, Pause, Pin, Play, RotateCcw, RotateCw, Trash2 } from "lucide-react";
import { Link, useNavigate } from "react-router";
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
import { InfoTip } from "@/components/ui/info-tip";
import { Sheet, SheetItem } from "@/components/ui/sheet";
import { MobileTopBar } from "@/components/mobile/top-bar";
import { TextTabs } from "@/components/mobile/text-tabs";
import { useIsMobile, useIsTouch } from "@/hooks/useMedia";
import { sheetActionsOnMobile, sheetOnMobile } from "@/lib/mobile";
import { formatBytes, formatDuration, formatSpeed } from "@/lib/format";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { DownloadOverview, DownloadTask } from "@/types/library";
import { HeldDownloadsButton } from "./held-downloads";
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
  const mobile = useIsMobile();
  const [filter, setFilter] = useState<Filter>("active");
  const query = useQuery<DownloadOverview, AppError>({ queryKey: queryKeys.downloads, queryFn: ipc.getDownloads, refetchInterval: 1000 });

  const entries = useMemo(() => toEntries(query.data?.tasks ?? []), [query.data]);
  const list = useMemo(() => entries.filter((x) => (filter === "done" ? isDone(x.task) : !isDone(x.task))), [entries, filter]);
  const o = query.data;

  const count = (f: Filter) => entries.filter((x) => (f === "done" ? isDone(x.task) : !isDone(x.task))).length;

  return (
    <Page
      title={t("pages.download.title")}
      subtitle={o ? <EngineStatus overview={o} /> : undefined}
      actions={mobile ? undefined : <HeldDownloadsButton />}
      onRefresh={() => query.refetch()}
      mobileHeader={
        <>
          <MobileTopBar title={t("pages.download.title")} />
          {/* 手机：速度、上传、剩余空间、BT 端口压成一行统计条，下面是进行中 / 已完成 Tab */}
          {o && <MobileStatBar overview={o} />}
          <TextTabs
            aria-label={t("pages.download.title")}
            value={filter}
            onChange={setFilter}
            options={(["active", "done"] as const).map((f) => ({ value: f, label: t(`download.filter.${f}`), count: query.data ? count(f) : undefined }))}
          />
        </>
      }
    >
      {mobile && o && o.engine.state !== "running" && (
        <div className="mb-3 self-start text-[13px]">
          <EngineStatus overview={o} />
        </div>
      )}
      {mobile && <HeldDownloadsButton className="mb-3 h-11 w-full" />}
      <AutoDownloadBanner />
      {query.isPending ? (
        <DownloadSkeleton />
      ) : query.isError ? (
        <ErrorState message={query.error.message} onRetry={() => void query.refetch()} />
      ) : (
        <div className="flex flex-1 flex-col gap-6 mobile:gap-4">
          {!mobile && <StatCards overview={query.data} updatedAt={query.dataUpdatedAt} />}
          {!mobile && (
          <div role="tablist" aria-label={t("pages.download.title")} className="inline-flex self-start rounded-lg bg-surface-3 p-0.5 mobile:flex mobile:self-stretch">
            {(["active", "done"] as const).map((f) => (
              <button
                key={f}
                role="tab"
                aria-selected={filter === f}
                onClick={() => setFilter(f)}
                className={cn(
                  "flex h-8 cursor-pointer items-center gap-1.5 rounded-md px-3.5 text-[13px] font-medium text-fg-muted transition-colors hover:text-fg mobile:h-10 mobile:flex-1 mobile:justify-center mobile:text-sm",
                  filter === f && "bg-surface-2 text-fg shadow-card",
                )}
              >
                {t(`download.filter.${f}`)}
                <span className="text-xs text-fg-subtle tabular-nums">{count(f)}</span>
              </button>
            ))}
          </div>
          )}
          {list.length === 0 ? (
            <EmptyState illustration={filter === "active" ? "download" : undefined} icon={Download} title={filter === "active" ? t("pages.download.emptyTitle") : t("download.noneDone")} description={filter === "active" ? t("pages.download.emptyDesc") : undefined} />
          ) : (
            <ul className="flex flex-col gap-3 mobile:gap-2.5">
              {list.map((e) =>
                mobile ? (
                  e.sources.length > 1 ? (
                    <MobileGroupCard key={e.task.id} primary={e.task} sources={e.sources} />
                  ) : (
                    <MobileTaskCard key={e.task.id} task={e.task} />
                  )
                ) : e.sources.length > 1 ? (
                  <GroupRow key={e.task.id} primary={e.task} sources={e.sources} />
                ) : (
                  <TaskRow key={e.task.id} task={e.task} />
                ),
              )}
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
  const card = "flex min-w-0 flex-col gap-1.5 rounded-xl bg-surface-2 px-4 py-3.5 shadow-card mobile:gap-1 mobile:px-3.5 mobile:py-3";
  const head = "flex items-center gap-1.5 text-xs text-fg-muted";
  const big = "text-[22px] leading-tight font-bold tabular-nums mobile:text-lg";
  return (
    <div className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-4 mobile:grid-cols-2 mobile:gap-2.5">
      <div className={card}>
        <span className={head}>
          <ArrowDown className="size-3.5" />
          {t("download.stat.down")}
        </span>
        <div className="flex items-end justify-between gap-2">
          <span className={big}>{formatSpeed(o.downloadSpeed)}</span>
          <span className="mobile:hidden">
            <Sparkline values={history} />
          </span>
        </div>
      </div>
      <div className={card}>
        <span className={head}>
          <ArrowUp className="size-3.5" />
          {t("download.stat.up")}
        </span>
        <span className={big}>{formatSpeed(o.uploadSpeed)}</span>
        <span className="text-xs text-fg-subtle mobile:text-fg-muted">{seeding ? t("download.stat.seeding", { count: seeding }) : t("download.stat.noSeeding")}</span>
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

/** 手机：一行四列统计（下载、上传、剩余空间、BT 端口）；端口一列点开看监听与连通性详情 */
function MobileStatBar({ overview: o }: { overview: DownloadOverview }) {
  const { t } = useTranslation();
  const seeding = o.tasks.filter((x) => x.state === "seeding").length;
  const n = o.network;
  const failed = !!n && (!!n.listenError || n.listenPort === 0);
  const details = n
    ? [
        failed ? t("download.port.listenFailed", { reason: n.listenError ?? "" }) : t("download.port.listening", { port: n.listenPort }),
        mappingLine(n, t),
        n.reachable ? t("download.port.reachableHint") : t("download.port.unreachableHint"),
        n.portLocked ? t("download.port.locked") : null,
      ].filter(Boolean)
    : [];
  const col = "flex min-w-0 flex-1 flex-col gap-0.5";
  const head = "flex items-center gap-1 text-[11px] text-fg-muted [&_svg]:size-3";
  const big = "truncate text-[15px] leading-tight font-bold tabular-nums";
  const port = (
    <div className={cn(col, "text-left")}>
      <span className={head}>
        <Globe />
        {t("download.stat.port")}
      </span>
      <span className="flex items-center gap-1">
        {n && <span aria-hidden className={cn("size-[7px] shrink-0 rounded-full", failed ? "bg-warning" : n.reachable ? "bg-success" : "bg-fg-subtle")} />}
        <span className={big}>{n && !failed ? n.listenPort : "—"}</span>
      </span>
    </div>
  );
  return (
    <div className="flex gap-2 border-b border-border px-4 pt-1 pb-2.5">
      <div className={col}>
        <span className={head}>
          <ArrowDown />
          {t("download.stat.down")}
        </span>
        <span className={big}>{formatSpeed(o.downloadSpeed)}</span>
      </div>
      <div className={col}>
        <span className={head}>
          <ArrowUp />
          {t("download.stat.up")}
        </span>
        <span className={big}>{formatSpeed(o.uploadSpeed)}</span>
        {seeding > 0 && <span className="text-[11px] text-fg-muted">{t("download.stat.seeding", { count: seeding })}</span>}
      </div>
      <div className={col}>
        <span className={head}>
          <HardDrive />
          {t("download.stat.free")}
        </span>
        <span className={big}>{o.freeSpace != null ? formatBytes(o.freeSpace) : "—"}</span>
      </div>
      {n ? (
        <InfoTip label={t("download.stat.port")} side="bottom" className="flex min-w-0 flex-1 items-start" content={<span className="block whitespace-pre-line break-all">{details.join("\n")}</span>}>
          {port}
        </InfoTip>
      ) : (
        port
      )}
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
  const touch = useIsTouch();
  const e = overview.engine;
  if (e.state === "running") return null;
  const msg = e.state === "unavailable" ? e.reason : e.message;
  if (touch)
    return (
      <InfoTip label={t("download.engineUnavailable")} side="bottom" content={<span className="block break-all">{msg}</span>}>
        <span role="status" className="flex min-h-8 items-center gap-1 rounded-md bg-warning/10 px-2 text-warning">
          <AlertTriangle className="size-3.5" />
          {t("download.engineUnavailable")}
          <span className="ml-1 text-xs underline underline-offset-2">{t("download.viewReason")}</span>
        </span>
      </InfoTip>
    );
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
  const touch = useIsTouch();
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
  // 触屏没有悬停：点卡片查看监听、映射与连通性详情
  if (touch)
    return (
      <InfoTip label={t("download.stat.port")} side="bottom" className="block w-full text-left" content={<span className="block whitespace-pre-line break-all">{details.join("\n")}</span>}>
        {body}
      </InfoTip>
    );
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
    <li className="flex animate-fade-in items-start gap-4 rounded-xl bg-surface-2 py-3.5 pr-3 pl-4 shadow-card transition-shadow hover:shadow-pop tablet:flex-wrap tablet:gap-y-1">
      <Cover src={primary.cover} alt={title} className="h-[62px] w-11 shrink-0 rounded-md" />
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-center gap-2.5">
          <p className="truncate text-[15px] font-semibold">{title}</p>
          <StatePill
            tone={running ? "active" : "muted"}
            title={parked ? t("download.parkedHint") : undefined}
            label={running ? t("download.state.parallel") : parked ? t("download.state.parked") : paused ? t("download.state.paused") : t("download.state.queued")}
          />
          <span className="ml-auto shrink-0 text-xs whitespace-nowrap text-fg-muted tabular-nums tablet:hidden">{stats.join(" · ")}</span>
        </div>
        <p className="mt-1 hidden text-xs text-fg-muted tabular-nums tablet:block">{stats.join(" · ")}</p>
        <Progress value={best} tone={running ? "accent" : "muted"} className="mt-1.5" />
        <p className="mt-1.5 truncate text-xs text-fg-subtle">{t("download.parallelHint")}</p>
        <ul className="mt-2.5 flex flex-col gap-2 border-l-2 border-border pl-3">
          {sources.map((s, i) => (
            <SourceLine key={s.id} task={s} index={i + 1} onKeep={() => act.mutate(() => ipc.keepDownloadSource(s.id))} />
          ))}
        </ul>
      </div>
      {/* 与普通条目相同的四个槽位，按钮位置不随状态变化 */}
      <div className="flex shrink-0 items-center gap-1 self-center tablet:basis-full tablet:justify-end">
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
        <RemoveDialog animeId={primary.animeId} onConfirm={(deleteFiles) => act.mutate(() => ipc.removeDownload(primary.id, deleteFiles))} />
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
          : task.policyPaused && task.state === "paused"
            ? t("download.state.policyPaused")
            : t(`download.state.${task.state}`);
  const hint = task.racing
    ? t("download.racingHint")
    : parked
      ? t("download.parkedHint")
      : task.detached
        ? t("download.detachedHint")
        : task.policyPaused && task.state === "paused"
          ? t("download.policyPausedHint")
          : null;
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
    <li className="flex animate-fade-in items-center gap-4 rounded-xl bg-surface-2 py-3.5 pr-3 pl-4 shadow-card transition-shadow hover:shadow-pop tablet:flex-wrap tablet:gap-y-1">
      <Cover src={task.cover} alt={title} className="h-[62px] w-11 shrink-0 rounded-md" />
      <div className="flex min-w-0 flex-1 flex-col gap-1.5">
        <div className="flex min-w-0 items-center gap-2.5">
          <p className="truncate text-[15px] font-semibold">{title}</p>
          <StatePill tone={pillTone(task, failed, waiting, parked)} label={stateLabel} />
          <span className="ml-auto shrink-0 text-xs whitespace-nowrap text-fg-muted tabular-nums tablet:hidden">{main.join(" · ")}</span>
        </div>
        <Progress value={task.progress} tone={tone} />
        {/* 平板竖屏：统计挪到进度条下一行，标题不再被挤压 */}
        <p className="hidden text-xs text-fg-muted tabular-nums tablet:block">{main.join(" · ")}</p>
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
      {/* 操作区固定四个槽位（重试 / 暂停或继续 / 重置导入 / 删除），按钮出现或消失时不改变行内宽度；平板竖屏换到第二行 */}
      <div className="flex shrink-0 items-center gap-1 tablet:basis-full tablet:justify-end">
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
        <RemoveDialog animeId={task.animeId} onConfirm={(deleteFiles) => act.mutate(() => ipc.removeDownload(task.id, deleteFiles))} />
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

function useLibraryEpisodeCount(animeId: number | null): number {
  const { data } = useQuery({
    queryKey: queryKeys.library,
    queryFn: ipc.listLibrary,
    enabled: animeId != null,
    staleTime: 60_000,
  });
  if (animeId == null || !data) return 0;
  return data.find((e) => e.animeId === animeId)?.episodes ?? 0;
}

function RemoveDialog({ animeId, onConfirm }: { animeId: number | null; onConfirm: (deleteFiles: boolean) => void }) {
  const { t } = useTranslation();
  const [deleteFiles, setDeleteFiles] = useState(false);
  const libraryCount = useLibraryEpisodeCount(animeId);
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
        <AlertDialog.Content
          className={cn("fixed top-1/2 left-1/2 z-50 w-[min(440px,90vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop", sheetOnMobile)}
        >
          <AlertDialog.Title className="text-base font-semibold">{t("download.removeTitle")}</AlertDialog.Title>
          <AlertDialog.Description className="mt-2 text-[13px] text-fg-muted">
            {t("download.removeDesc")}
            {libraryCount > 0 && ` ${t("download.removeLibraryHint", { count: libraryCount })}`}
          </AlertDialog.Description>
          <label className="mt-4 flex cursor-pointer items-center gap-2.5 text-[13px]">
            <input type="checkbox" checked={deleteFiles} onChange={(e) => setDeleteFiles(e.target.checked)} className="size-4 accent-[var(--danger)]" />
            {t("download.removeFiles")}
          </label>
          <div className={cn("mt-6 flex justify-end gap-2", sheetActionsOnMobile)}>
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

/* ───────── 手机端（< 768）：两行任务卡片 + 「···」操作表 ───────── */

/** 需要确认的操作：确认抽屉的文案与执行 */
interface PendingConfirm {
  title: string;
  description: string;
  confirmLabel: string;
  danger?: boolean;
  run: () => void;
}

type MobileSheet = { kind: "more" } | { kind: "remove" } | { kind: "confirm"; confirm: PendingConfirm } | null;

/** 确认抽屉：取消 / 确认等分一行；危险操作不允许点遮罩关闭 */
function ConfirmSheet({ confirm, onClose }: { confirm: PendingConfirm; onClose: () => void }) {
  const { t } = useTranslation();
  return (
    <Sheet
      open
      onOpenChange={(o) => !o && onClose()}
      title={confirm.title}
      modalOnly={confirm.danger}
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button
            variant={confirm.danger ? "danger" : "primary"}
            className={confirm.danger ? "bg-danger text-white" : undefined}
            onClick={() => {
              onClose();
              confirm.run();
            }}
          >
            {confirm.confirmLabel}
          </Button>
        </>
      }
    >
      <p className="text-sm leading-relaxed text-fg-muted">{confirm.description}</p>
    </Sheet>
  );
}

/** 删除任务抽屉：可勾选同时删除已下载的文件 */
function RemoveSheet({ animeId, onConfirm, onClose }: { animeId: number | null; onConfirm: (deleteFiles: boolean) => void; onClose: () => void }) {
  const { t } = useTranslation();
  const [deleteFiles, setDeleteFiles] = useState(false);
  const libraryCount = useLibraryEpisodeCount(animeId);
  return (
    <Sheet
      open
      onOpenChange={(o) => !o && onClose()}
      title={t("download.removeTitle")}
      modalOnly
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button
            variant="danger"
            className="bg-danger text-white"
            onClick={() => {
              onClose();
              onConfirm(deleteFiles);
            }}
          >
            {t("download.remove")}
          </Button>
        </>
      }
    >
      <p className="text-sm leading-relaxed text-fg-muted">
        {t("download.removeDesc")}
        {libraryCount > 0 && ` ${t("download.removeLibraryHint", { count: libraryCount })}`}
      </p>
      <label className="mt-3 flex min-h-11 items-center gap-3 text-[15px]">
        <input type="checkbox" checked={deleteFiles} onChange={(e) => setDeleteFiles(e.target.checked)} className="size-5 accent-[var(--danger)]" />
        {t("download.removeFiles")}
      </label>
    </Sheet>
  );
}

/** 卡片上的一个主操作（高 40px，图标 + 文字） */
function PrimaryAction({ label, icon, onClick, tone = "secondary" }: { label: string; icon: React.ReactNode; onClick: () => void; tone?: "secondary" | "primary" }) {
  return (
    <Button variant={tone} className="h-10 gap-1.5 px-3.5 text-sm [&_svg]:size-4" onClick={onClick}>
      {icon}
      {label}
    </Button>
  );
}

function MoreButton({ onClick }: { onClick: () => void }) {
  const { t } = useTranslation();
  return (
    <button type="button" aria-label={t("common.more")} onClick={onClick} className="-mr-1.5 flex size-11 items-center justify-center rounded-full text-fg-muted active:bg-surface-3">
      <MoreHorizontal className="size-5" />
    </button>
  );
}

/** 卡片头部：封面缩略图（有番剧时点击进入详情）+ 番名一行 + 「第 N 集 · 状态」一行 + 右上「···」 */
function MobileCardHead({ task, title, pill, onMore }: { task: DownloadTask; title: string; pill: React.ReactNode; onMore: () => void }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const go = task.animeId != null ? () => void navigate(`/anime/${task.animeId}`) : undefined;
  const name = task.animeTitle ?? task.title;
  return (
    <div className="flex gap-2.5">
      <button type="button" disabled={!go} onClick={go} aria-label={title} className="shrink-0 disabled:cursor-default">
        <Cover src={task.cover} alt={title} className="h-[58px] w-11 rounded-[5px]" />
      </button>
      <div className="flex min-w-0 flex-1 flex-col justify-center gap-1">
        <p className={cn("text-[15px] leading-snug font-semibold", task.animeTitle ? "truncate" : "line-clamp-2 break-all")}>{name}</p>
        <div className="flex flex-wrap items-center gap-1.5 text-[12.5px] text-fg-muted">
          {task.animeTitle && task.episode != null && <span>{t("anime.episodeN", { n: task.episode })}</span>}
          {pill}
        </div>
      </div>
      <div className="-mt-1.5 shrink-0 self-start">
        <MoreButton onClick={onMore} />
      </div>
    </div>
  );
}

function MobileTaskCard({ task }: { task: DownloadTask }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const act = useTaskAction();
  const [sheet, setSheet] = useState<MobileSheet>(null);
  const close = () => setSheet(null);

  const title = entryTitle(task, t);
  const failed = task.state === "error" && !task.superseded;
  const waiting = task.state === "downloading" && task.queued;
  const parked = task.state === "downloading" && !waiting && task.parked && !task.racing;
  const stateLabel = task.superseded
    ? t("download.state.superseded")
    : task.racing && !isDone(task)
      ? t("download.state.racing")
      : waiting
        ? t("download.state.queued")
        : parked
          ? t("download.state.parked")
          : task.policyPaused && task.state === "paused"
            ? t("download.state.policyPaused")
            : t(`download.state.${task.state}`);
  const hint = task.racing
    ? t("download.racingHint")
    : parked
      ? t("download.parkedHint")
      : task.detached
        ? t("download.detachedHint")
        : task.policyPaused && task.state === "paused"
          ? t("download.policyPausedHint")
          : null;
  const tone = failed ? "danger" : task.superseded ? "muted" : isDone(task) ? "success" : task.state === "paused" || task.state === "queued" || waiting || parked ? "muted" : "accent";
  const stats = [
    `${Math.floor(task.progress * 100)}%`,
    task.size ? `${formatBytes(task.downloaded)} / ${formatBytes(task.size)}` : null,
    task.state === "downloading" && !waiting && task.dlSpeed > 0 ? formatSpeed(task.dlSpeed) : null,
    task.state === "downloading" && !waiting && !parked && task.eta ? t("download.eta", { time: formatDuration(task.eta) }) : null,
    task.state === "seeding" && task.upSpeed > 0 ? `↑ ${formatSpeed(task.upSpeed)}` : null,
  ].filter(Boolean);
  const extra = peerStats(task, t);
  const tracker = trackerTitle(task);
  const message = task.organizeError ? t("download.organizeFailed", { reason: task.organizeError }) : (task.error ?? hint ?? task.organizeNote ?? null);

  const run = (fn: () => Promise<void>) => act.mutate(fn);
  const retry = () => run(() => ipc.retryDownload(task.id));
  const confirmRevert: PendingConfirm = { title: t("download.revertTitle"), description: t("download.revertDesc"), confirmLabel: t("download.revert"), run: retry };
  const confirmKeep: PendingConfirm = { title: t("download.keepTitle"), description: t("download.keepDesc"), confirmLabel: t("download.keep"), run: retry };
  const confirmReset: PendingConfirm = {
    title: t("download.resetTitle"),
    description: t("download.resetDesc"),
    confirmLabel: t("download.reset"),
    danger: true,
    run: () => run(() => ipc.resetDownloadEpisode(task.id)),
  };

  // 第一类：重试 / 改回 / 保留此版本
  const fix = task.superseded
    ? { label: t("download.revert"), icon: <RotateCw />, onClick: () => setSheet({ kind: "confirm", confirm: confirmRevert }) }
    : task.racing
      ? { label: t("download.keep"), icon: <Pin />, onClick: () => setSheet({ kind: "confirm", confirm: confirmKeep }) }
      : task.state === "error" || task.organizeError
        ? { label: t("download.retry"), icon: <RotateCw />, onClick: retry }
        : null;
  // 第二类：暂停 / 继续 / 继续做种
  const toggle =
    task.state === "downloading" || task.state === "seeding"
      ? { label: t("download.pause"), icon: <Pause />, onClick: () => run(() => ipc.pauseDownload(task.id)) }
      : task.state === "paused"
        ? { label: t("download.resume"), icon: <Play />, onClick: () => run(() => ipc.resumeDownload(task.id)) }
        : task.state === "completed" && task.peers
          ? { label: t("download.resumeSeeding"), icon: <Play />, onClick: () => run(() => ipc.resumeDownload(task.id)) }
          : null;
  // 卡片上只露一个：出错 / 换源类优先，其次暂停继续
  const primary = fix ?? toggle;
  const canReset = task.resettable && !isDone(task);

  return (
    <li className="animate-fade-in rounded-xl bg-surface-2 p-3 shadow-card">
      <MobileCardHead task={task} title={title} pill={<StatePill tone={pillTone(task, failed, waiting, parked)} label={stateLabel} />} onMore={() => setSheet({ kind: "more" })} />
      <Progress value={task.progress} tone={tone} className="mt-2.5" />
      <div className="mt-1.5 flex min-h-11 items-center gap-2">
        <p className="min-w-0 flex-1 text-xs text-fg-muted tabular-nums">{stats.join(" · ")}</p>
        {primary && <PrimaryAction label={primary.label} icon={primary.icon} onClick={primary.onClick} tone={fix && !task.superseded && !task.racing ? "primary" : "secondary"} />}
      </div>
      {message && (
        <p data-selectable className={cn("mt-1.5 line-clamp-2 text-[13px] break-all", failed ? "font-medium text-danger" : task.organizeError ? "text-warning" : "text-fg-muted")}>
          {message}
        </p>
      )}
      {extra.length > 0 && <p className="mt-1 text-xs text-fg-muted tabular-nums">{extra.join(" · ")}</p>}

      <Sheet open={sheet?.kind === "more"} onOpenChange={(o) => !o && close()} title={title} description={<span data-selectable className="line-clamp-3 break-all">{task.title}</span>}>
        <div className="flex flex-col">
          {fix && (
            <SheetItem onSelect={() => (close(), fix.onClick())}>
              {fix.icon}
              {fix.label}
            </SheetItem>
          )}
          {toggle && (
            <SheetItem onSelect={() => (close(), toggle.onClick())}>
              {toggle.icon}
              {toggle.label}
            </SheetItem>
          )}
          {task.animeId != null && (
            <SheetItem onSelect={() => (close(), void navigate(`/anime/${task.animeId}`))}>
              <ExternalLink />
              {t("download.viewAnime")}
            </SheetItem>
          )}
          {canReset && (
            <SheetItem onSelect={() => setSheet({ kind: "confirm", confirm: confirmReset })}>
              <RotateCcw />
              {t("download.reset")}
            </SheetItem>
          )}
          <SheetItem danger onSelect={() => setSheet({ kind: "remove" })}>
            <Trash2 />
            {t("download.remove")}
          </SheetItem>
        </div>
        {(extra.length > 0 || tracker) && (
          <p data-selectable className="mt-3 rounded-lg bg-surface-3 px-3 py-2.5 text-xs leading-relaxed break-all text-fg-muted">
            {[extra.join(" · "), tracker].filter(Boolean).join("\n")}
          </p>
        )}
      </Sheet>
      {sheet?.kind === "confirm" && <ConfirmSheet confirm={sheet.confirm} onClose={close} />}
      {sheet?.kind === "remove" && <RemoveSheet animeId={task.animeId} onClose={close} onConfirm={(deleteFiles) => run(() => ipc.removeDownload(task.id, deleteFiles))} />}
    </li>
  );
}

/** 多来源并行的一集：整体进度 + 逐个来源（每个来源可「只保留此来源」），整组的暂停 / 继续 / 重置 / 删除在操作表里 */
function MobileGroupCard({ primary, sources }: { primary: DownloadTask; sources: DownloadTask[] }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const act = useTaskAction();
  const [sheet, setSheet] = useState<MobileSheet>(null);
  const close = () => setSheet(null);

  const title = entryTitle(primary, t);
  const states = sources.map(sourceState);
  const running = states.includes("downloading");
  const parked = !running && states.includes("parked");
  const paused = !running && !parked && states.some((s) => s === "paused");
  const best = Math.max(...sources.map((s) => s.progress));
  const speed = sources.reduce((n, s) => n + (["downloading", "parked"].includes(sourceState(s)) ? s.dlSpeed : 0), 0);
  const stats = [`${Math.floor(best * 100)}%`, speed > 0 ? formatSpeed(speed) : null, t("download.sourceCount", { count: sources.length })].filter(Boolean);
  const run = (fn: () => Promise<void>) => act.mutate(fn);
  const toggle =
    running || parked
      ? { label: t("download.pause"), icon: <Pause />, onClick: () => run(() => ipc.pauseDownload(primary.id)) }
      : paused
        ? { label: t("download.resume"), icon: <Play />, onClick: () => run(() => ipc.resumeDownload(primary.id)) }
        : null;
  const canReset = primary.resettable && !isDone(primary);

  return (
    <li className="animate-fade-in rounded-xl bg-surface-2 p-3 shadow-card">
      <MobileCardHead
        task={primary}
        title={title}
        pill={
          <StatePill
            tone={running ? "active" : "muted"}
            label={running ? t("download.state.parallel") : parked ? t("download.state.parked") : paused ? t("download.state.paused") : t("download.state.queued")}
          />
        }
        onMore={() => setSheet({ kind: "more" })}
      />
      <Progress value={best} tone={running ? "accent" : "muted"} className="mt-2.5" />
      <div className="mt-1.5 flex min-h-11 items-center gap-2">
        <p className="min-w-0 flex-1 text-xs text-fg-muted tabular-nums">{stats.join(" · ")}</p>
        {toggle && <PrimaryAction label={toggle.label} icon={toggle.icon} onClick={toggle.onClick} />}
      </div>
      <p className="mt-1 text-[13px] text-fg-muted">{parked ? t("download.parkedHint") : t("download.parallelHint")}</p>
      <ul className="mt-3 flex flex-col gap-3 border-l-2 border-border pl-3">
        {sources.map((s, i) => {
          const st = sourceState(s);
          const line = [
            `${Math.floor(s.progress * 100)}%`,
            s.size ? `${formatBytes(s.downloaded)} / ${formatBytes(s.size)}` : null,
            st === "downloading" || (st === "parked" && s.dlSpeed > 0) ? formatSpeed(s.dlSpeed) : null,
            st === "downloading" && s.eta ? t("download.eta", { time: formatDuration(s.eta) }) : null,
          ].filter(Boolean);
          return (
            <li key={s.id}>
              <div className="flex items-baseline justify-between gap-3 text-[13px]">
                <span className="font-medium">{t("download.sourceN", { n: i + 1 })}</span>
                <span className={cn("shrink-0 text-xs", st === "error" ? "text-danger" : "text-fg-muted")}>{t(`download.sourceState.${st}`)}</span>
              </div>
              <p data-selectable className="mt-0.5 line-clamp-2 text-xs break-all text-fg-muted">
                {s.title}
              </p>
              {s.error && <p className={cn("mt-0.5 text-xs break-all", st === "error" ? "text-danger" : "text-warning")}>{s.error}</p>}
              <Progress value={s.progress} tone={st === "error" ? "danger" : st === "downloading" ? "accent" : "muted"} className="mt-1.5 h-1" />
              <div className="mt-1 flex min-h-10 items-center gap-2">
                <p className="min-w-0 flex-1 text-xs text-fg-muted tabular-nums">{line.join(" · ")}</p>
                <Button
                  variant="ghost"
                  className="h-10 gap-1 px-2.5 text-[13px] [&_svg]:size-4"
                  onClick={() =>
                    setSheet({
                      kind: "confirm",
                      confirm: { title: t("download.keepSourceTitle"), description: t("download.keepSourceDesc"), confirmLabel: t("download.keepSource"), run: () => run(() => ipc.keepDownloadSource(s.id)) },
                    })
                  }
                >
                  <Pin />
                  {t("download.keepSource")}
                </Button>
              </div>
            </li>
          );
        })}
      </ul>

      <Sheet open={sheet?.kind === "more"} onOpenChange={(o) => !o && close()} title={title}>
        <div className="flex flex-col">
          {toggle && (
            <SheetItem onSelect={() => (close(), toggle.onClick())}>
              {toggle.icon}
              {toggle.label}
            </SheetItem>
          )}
          {primary.animeId != null && (
            <SheetItem onSelect={() => (close(), void navigate(`/anime/${primary.animeId}`))}>
              <ExternalLink />
              {t("download.viewAnime")}
            </SheetItem>
          )}
          {canReset && (
            <SheetItem
              onSelect={() =>
                setSheet({
                  kind: "confirm",
                  confirm: { title: t("download.resetTitle"), description: t("download.resetDesc"), confirmLabel: t("download.reset"), danger: true, run: () => run(() => ipc.resetDownloadEpisode(primary.id)) },
                })
              }
            >
              <RotateCcw />
              {t("download.reset")}
            </SheetItem>
          )}
          <SheetItem danger onSelect={() => setSheet({ kind: "remove" })}>
            <Trash2 />
            {t("download.remove")}
          </SheetItem>
        </div>
      </Sheet>
      {sheet?.kind === "confirm" && <ConfirmSheet confirm={sheet.confirm} onClose={close} />}
      {sheet?.kind === "remove" && <RemoveSheet animeId={primary.animeId} onClose={close} onConfirm={(deleteFiles) => run(() => ipc.removeDownload(primary.id, deleteFiles))} />}
    </li>
  );
}

/** 自动下载关闭时（在线追番模式、保存位置待配置或不可用）说明原因与入口 */
function AutoDownloadBanner() {
  const { t } = useTranslation();
  const status = useWatchStatus().data;
  if (!status || status.autoDownload) return null;
  return (
    <div className="mb-4 flex items-center gap-3 rounded-xl bg-surface-2 px-4 py-3 text-[13px] shadow-card mobile:mb-3">
      <span className="min-w-0 flex-1 text-fg-muted">{t(status.gate === "online" ? "download.onlineModeBanner" : "download.storageBanner")}</span>
      <Link to="/settings" className="shrink-0 text-accent hover:underline">
        {t("watchMode.openStorage")}
      </Link>
    </div>
  );
}
