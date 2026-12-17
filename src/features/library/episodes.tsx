import { useEffect, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Check, CheckCheck, Download, FolderCog, MoreHorizontal, Play, RefreshCw, RotateCcw, Trash2 } from "lucide-react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { Tooltip } from "@/components/ui/tooltip";
import { Menu, MenuItem } from "@/components/ui/menu";
import { Sheet, SheetItem } from "@/components/ui/sheet";
import { useIsMobile } from "@/hooks/useMedia";
import { usePlay, usePlayerState } from "@/hooks/usePlayer";
import { useSettings } from "@/hooks/useSettings";
import { isMac, needsMpv } from "./player-route";
import { formatBytes, formatDuration } from "@/lib/format";
import { ipc } from "@/services/ipc";
import { isDesktopLocal } from "@/services/runtime";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { MediaFile } from "@/types/library";
import { cn } from "@/lib/utils";

export const fileName = (f: { path: string }) => f.path.split(/[\\/]/).pop() ?? f.path;

/**
 * 「继续」播哪一集：最近播放的那一集没看完就接着播，看完了播它的下一集；
 * 没播过的番从第一个未看完的剧集开始。`playable` 按集数排好序。
 */
export function resumeTarget(playable: MediaFile[]): MediaFile | undefined {
  const last = playable.reduce<MediaFile | undefined>((a, f) => (f.playedAt && (!a?.playedAt || f.playedAt > a.playedAt) ? f : a), undefined);
  if (last?.playedAt) {
    if (!last.finished || (last.position ?? 0) > 5) return last;
    const after = playable.slice(playable.indexOf(last) + 1);
    return after.find((f) => !f.finished) ?? after[0] ?? last;
  }
  return playable.find((f) => !f.finished) ?? playable[0];
}

/** 一部番在媒体库里的文件与播放状态；番剧详情页与本地番剧页共用 */
export function useLibraryPlayback(animeId: number | null, title: string, enabled = true) {
  // 有番剧 ID 时后端只按 ID 查，标题不参与
  const files = useQuery<MediaFile[], AppError>({
    queryKey: queryKeys.libraryFiles(animeId, animeId != null ? "" : title),
    queryFn: () => ipc.listLibraryFiles(animeId, title),
    enabled,
  });
  const player = usePlayerState();
  const play = usePlay();
  const playerSettings = useSettings().data?.player;
  const list = files.data ?? [];
  const playable = list.filter((f) => !f.missing);
  // 只有要用 mpv 播放的文件（开了超分 / 插帧，或 macOS 上的 MKV）才受「找不到 mpv」影响
  const mpvMissing = !!player.data && !player.data.mpvAvailable && playable.some((f) => needsMpv(f, playerSettings));
  return {
    files,
    list,
    next: resumeTarget(playable),
    available: !!player.data?.available,
    unavailable: mpvMissing,
    canPlay: !!player.data?.available && !play.isPending,
    playingId: player.data?.playingMediaId ?? null,
    play: (f: MediaFile) => play.mutate(f),
  };
}

export type LibraryPlayback = ReturnType<typeof useLibraryPlayback>;

/** 「管理文件」开关：文件删光时自动退出，免得停在空列表里 */
export function useManaging(pb: LibraryPlayback) {
  const [managing, setManaging] = useState(false);
  const empty = pb.list.length === 0;
  useEffect(() => {
    if (empty) setManaging(false);
  }, [empty]);
  return [managing && !empty, () => setManaging((v) => !v)] as const;
}

/** 详情页唯一的主按钮：播放 / 继续下一集。没有本地文件时不显示 */
export function PlayButton({ pb }: { pb: LibraryPlayback }) {
  const { t } = useTranslation();
  const next = pb.next;
  if (!pb.list.length) return null;
  return (
    <Button size="lg" variant="primary" disabled={!next || !pb.canPlay} onClick={() => next && pb.play(next)}>
      <Play className="fill-current" />
      {next?.episode == null
        ? t("player.play")
        : (next.position ?? 0) > 5
          ? t("player.resumeEp", { n: next.episode })
          : t("player.playEp", { n: next.episode })}
    </Button>
  );
}

/** 剧集区标题右侧的「管理文件 / 完成」：切换下方的剧集格子与文件列表，放在它控制的区域旁边 */
export function ManageToggle({ pb, managing, onManage }: { pb: LibraryPlayback; managing: boolean; onManage: () => void }) {
  const { t } = useTranslation();
  if (!pb.list.length) return null;
  return (
    <Button size="sm" variant={managing ? "secondary" : "ghost"} className="mobile:h-10" onClick={onManage}>
      {managing ? <Check /> : <FolderCog />}
      {managing ? t("library.doneManaging") : t("library.manageFiles")}
    </Button>
  );
}

/** 区块标题；右侧可放与这块内容相关的操作 */
export function SectionHead({ title, note, action }: { title: string; note?: string; action?: ReactNode }) {
  return (
    <div className="mb-3 flex min-h-8 items-center justify-between gap-4 mobile:flex-wrap mobile:gap-x-3 mobile:gap-y-1">
      <h2 className="flex items-baseline gap-2.5 text-[15px] font-semibold">
        {title}
        {note && <span className="text-[13px] font-normal text-fg-muted tabular-nums">{note}</span>}
      </h2>
      {action && <div className="flex items-center gap-1 mobile:-mr-2">{action}</div>}
    </div>
  );
}

/**
 * 要用 mpv 播放的文件却找不到 mpv（macOS 15 以下没有随应用分发）：这是一种状态而不是操作，用操作区下方的一条提示说明，
 * 附「获取 mpv」与「重新检测」；能正常播放时不显示
 */
export function PlayerNotice({ pb }: { pb: LibraryPlayback }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  if (!pb.list.length || !pb.unavailable) return null;
  return (
    <div role="status" className="mt-4 flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg bg-warning/10 px-4 py-2.5 text-[13px] text-warning">
      <AlertTriangle className="size-4 shrink-0" />
      <span className="min-w-0 flex-1">{t(isMac ? "player.unavailableMac" : "player.unavailable")}</span>
      <span className="flex shrink-0 items-center gap-1">
        {isDesktopLocal() && isMac && (
          <Button size="sm" variant="ghost" className="text-warning hover:bg-warning/15 hover:text-warning" onClick={() => void ipc.openMpvDownload().catch((e: AppError) => toast.error(t("common.errorTitle"), e.message))}>
            <Download />
            {t("player.getMpv")}
          </Button>
        )}
        <Button size="sm" variant="ghost" className="text-warning hover:bg-warning/15 hover:text-warning" onClick={() => void qc.invalidateQueries({ queryKey: ["player"] })}>
          <RefreshCw />
          {t("player.recheck")}
        </Button>
      </span>
    </div>
  );
}

/** 本地文件的说明：文件名 · 大小 · 观看进度 */
export function fileDetail(f: MediaFile, t: TFunction) {
  if (f.trashPending) return fileLabel(f, t);
  if (f.missing) return t("library.fileMissing");
  const pct = f.duration && f.position && !f.finished ? f.position / f.duration : 0;
  return [
    fileName(f),
    formatBytes(f.size),
    f.finished ? t("player.watched") : pct > 0 ? t("player.progressAt", { pos: formatDuration(f.position), dur: formatDuration(f.duration) }) : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

function fileLabel(file: MediaFile, t: TFunction) {
  if (file.trashPending) return `${fileName(file)} · ${t("library.trashPending")}`;
  return file.missing ? t("library.fileMissing") : fileName(file);
}

/** 文件的大小 · 观看进度（不含文件名） */
function fileMeta(f: MediaFile, t: TFunction) {
  const pct = f.duration && f.position && !f.finished ? f.position / f.duration : 0;
  return [formatBytes(f.size), f.finished ? t("player.watched") : pct > 0 ? t("player.progressAt", { pos: formatDuration(f.position), dur: formatDuration(f.duration) }) : null]
    .filter(Boolean)
    .join(" · ");
}

/**
 * 剧集格子。有本地文件时可点击播放，并显示看完 / 进度 / 正在播放；
 * 没有文件时只是展示（`found`：已找到资源，`aired`：是否已播出）。
 */
export function EpisodeTile({
  label,
  tooltip,
  file,
  playing,
  isNext,
  canPlay,
  onPlay,
  found,
  aired = true,
  wide,
  onDetail,
  onOnline,
  onlineWatched,
}: {
  label: ReactNode;
  tooltip: ReactNode;
  file?: MediaFile;
  playing?: boolean;
  isNext?: boolean;
  canPlay?: boolean;
  onPlay?: (f: MediaFile) => void;
  found?: boolean;
  aired?: boolean;
  wide?: boolean;
  /** 触屏：点格子打开单集抽屉（代替悬停提示），不直接播放 */
  onDetail?: () => void;
  /** 在线追番模式：没有本地文件的已播集点击后在线选源播放 */
  onOnline?: () => void;
  /** 在线看过（共享剧集进度） */
  onlineWatched?: boolean;
}) {
  const { t } = useTranslation();
  const pct = file?.duration && file.position && !file.finished ? file.position / file.duration : 0;
  const base = cn(
    // 不加颜色过渡：快速划过一排格子时，悬停样式要跟得上指针（与网页播放页的选集方块一致）
    "relative flex h-11 items-center justify-center overflow-hidden rounded-md text-[13px] tabular-nums ring-1",
    wide && "justify-start gap-2 px-3",
  );
  const content = <span className={cn(wide && "truncate")}>{label}</span>;

  if (onDetail) {
    return (
      <button
        type="button"
        aria-label={typeof label === "string" || typeof label === "number" ? String(label) : undefined}
        aria-haspopup="dialog"
        onClick={onDetail}
        className={cn(
          base,
          "active:scale-95",
          !file
            ? cn("ring-inset", found ? "text-accent/80 ring-accent/30" : "text-fg-subtle ring-border", !aired && "opacity-40")
            : playing
              ? "bg-accent font-semibold text-accent-fg ring-accent"
              : cn("bg-surface-2 shadow-[0_1px_2px_rgb(0_0_0/0.04)] ring-border", file.finished ? "text-fg-subtle" : "font-medium text-fg"),
          file && isNext && !playing && "text-accent ring-2 ring-accent",
          file?.missing && "opacity-40",
        )}
      >
        {content}
        {file?.finished && !playing && <Check aria-label={t("player.watched")} className="absolute top-0.5 right-0.5 size-3 text-success" strokeWidth={3} />}
        {pct > 0 && (
          <span className="absolute inset-x-0 bottom-0 h-[3px] bg-black/10">
            <span className={cn("block h-full", playing ? "bg-accent-fg" : "bg-accent")} style={{ width: `${Math.min(1, pct) * 100}%` }} />
          </span>
        )}
      </button>
    );
  }

  if ((!file || file.missing) && onOnline && aired) {
    return (
      <Tooltip side="top" content={tooltip}>
        <button
          type="button"
          onClick={onOnline}
          className={cn(base, "ring-inset ring-accent/40 hover:bg-accent/10 hover:text-accent", onlineWatched ? "text-fg-subtle" : "text-fg")}
        >
          {content}
          {onlineWatched && <Check aria-label={t("player.watched")} className="absolute top-0.5 right-0.5 size-3 text-success" strokeWidth={3} />}
        </button>
      </Tooltip>
    );
  }
  if (!file) {
    return (
      <Tooltip side="top" content={tooltip}>
        <div className={cn(base, "ring-inset", found ? "text-accent/80 ring-accent/30" : "text-fg-subtle ring-border", !aired && "opacity-40")}>{content}</div>
      </Tooltip>
    );
  }
  return (
    <Tooltip side="top" content={tooltip}>
      {/* 禁用的按钮收不到指针事件：由外层 span 触发提示 */}
      <span className={cn("grid", (!canPlay || file.missing) && "cursor-not-allowed")}>
        <button
          aria-label={`${t("player.play")} ${typeof label === "string" || typeof label === "number" ? label : ""}`}
          disabled={!canPlay || file.missing}
          onClick={() => onPlay?.(file)}
          className={cn(
            base,
            "disabled:pointer-events-none",
            // 已下载的集是白色卡片，看过的文字变淡；悬停只描主题色边、铺一层浅粉，不整块翻成实心色
            playing
              ? "bg-accent font-semibold text-accent-fg ring-accent"
              : cn(
                  "bg-surface-2 shadow-[0_1px_2px_rgb(0_0_0/0.04)] ring-border enabled:hover:bg-accent-soft enabled:hover:text-accent enabled:hover:ring-accent",
                  file.finished ? "text-fg-subtle" : "font-medium text-fg",
                ),
            isNext && !playing && "text-accent ring-2 ring-accent",
            file.missing && "opacity-40",
          )}
        >
          {wide && <Play className="size-3.5 shrink-0 fill-current opacity-70" />}
          {content}
          {file.finished && !playing && <Check aria-label={t("player.watched")} className="absolute top-0.5 right-0.5 size-3 text-success" strokeWidth={3} />}
          {pct > 0 && (
            <span className="absolute inset-x-0 bottom-0 h-[3px] bg-black/10">
              <span className={cn("block h-full", playing ? "bg-accent-fg" : "bg-accent")} style={{ width: `${Math.min(1, pct) * 100}%` }} />
            </span>
          )}
        </button>
      </span>
    </Tooltip>
  );
}

/** 网格里放不下的文件（没有集号、或集号不在剧集列表里）：宽格子显示文件名 */
export function OtherFiles({ title, files, pb, action }: { title: string; files: MediaFile[]; pb: LibraryPlayback; action?: ReactNode }) {
  const { t } = useTranslation();
  if (!files.length) return null;
  return (
    <section>
      <SectionHead title={title} action={action} />
      <div className="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-2">
        {files.map((f) => (
          <EpisodeTile
            key={f.id}
            wide
            label={f.episode != null ? t("anime.episodeN", { n: f.episode }) : fileName(f)}
            tooltip={<span className="block max-w-96 break-all">{fileDetail(f, t)}</span>}
            file={f}
            playing={pb.playingId === f.id}
            isNext={pb.next?.id === f.id}
            canPlay={pb.canPlay}
            onPlay={pb.play}
          />
        ))}
      </div>
    </section>
  );
}

/** 标记已看 / 未看后刷新媒体库 */
export function useSetWatched() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  return useMutation<void, AppError, { ids: number[]; watched: boolean; allVersions?: boolean }>({
    mutationFn: ({ ids, watched, allVersions }) => ipc.setWatched(ids, watched, allVersions),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["library-files"] });
      void qc.invalidateQueries({ queryKey: queryKeys.library });
    },
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });
}

/** 管理文件：查看文件名、大小，标记已看 / 未看，删除单集 */
export function FileList({ files, action }: { files: MediaFile[]; action?: ReactNode }) {
  const { t } = useTranslation();
  const mark = useSetWatched();
  const present = files.filter((f) => !f.missing);
  const allWatched = present.length > 0 && present.every((f) => f.finished);
  return (
    <section>
      <SectionHead
        title={t("library.manageFiles")}
        action={
          <>
            {present.length > 0 && (
              <Button variant="ghost" size="sm" disabled={mark.isPending} onClick={() => mark.mutate({ ids: present.map((f) => f.id), watched: !allWatched, allVersions: allWatched })}>
                {allWatched ? <RotateCcw /> : <CheckCheck />}
                {allWatched ? t("library.markAllUnwatched") : t("library.markAllWatched")}
              </Button>
            )}
            {action}
          </>
        }
      />
      <ul className="divide-y divide-border overflow-hidden rounded-xl border border-border bg-surface-2 shadow-card">
        {files.map((f) => (
          <FileRow key={f.id} file={f} />
        ))}
      </ul>
    </section>
  );
}

/** 删除媒体库里的一个文件 */
export function useDeleteMediaFile() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  return useMutation<string | null, AppError, { id: number; resumeOnly?: boolean }>({
    mutationFn: ({ id, resumeOnly }) => ipc.deleteMediaFile(id, resumeOnly),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ["library-files"] });
      void qc.invalidateQueries({ queryKey: queryKeys.library });
      void qc.invalidateQueries({ queryKey: queryKeys.subscriptions });
    },
    onSuccess: (unfollowError) => {
      if (unfollowError) toast.error(t("library.deletedUnfollowFailed"), unfollowError);
      else toast.info(t("library.deleted"));
    },
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });
}

/** 手机端删除确认：底部抽屉，不能点遮罩关闭 */
function DeleteFileSheet({ open, onOpenChange, onConfirm }: { open: boolean; onOpenChange: (v: boolean) => void; onConfirm: () => void }) {
  const { t } = useTranslation();
  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      modalOnly
      title={t("library.deleteTitle")}
      description={t("library.deleteDesc")}
      footer={
        <>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>
            {t("common.cancel")}
          </Button>
          <Button
            variant="danger"
            onClick={() => {
              onOpenChange(false);
              onConfirm();
            }}
          >
            {t("library.delete")}
          </Button>
        </>
      }
    >
      {null}
    </Sheet>
  );
}

function FileRow({ file: f }: { file: MediaFile }) {
  const { t } = useTranslation();
  const mobile = useIsMobile();
  const mark = useSetWatched();
  const remove = useDeleteMediaFile();
  const [confirming, setConfirming] = useState(false);
  const retry = () => remove.mutate({ id: f.id, resumeOnly: true });

  if (mobile) {
    // 手机：两行（文件名、大小 · 状态），行尾「···」收起标记已看与删除
    return (
      <li className={cn("flex items-center gap-3 py-2 pr-1 pl-3", f.missing && "opacity-50")}>
        <span className="w-12 shrink-0 text-sm font-medium tabular-nums">{f.episode != null ? t("anime.episodeN", { n: f.episode }) : "—"}</span>
        <div className="min-w-0 flex-1">
          <p data-selectable className="line-clamp-2 text-sm break-all text-fg">
            {fileLabel(f, t)}
          </p>
          <p className="mt-0.5 text-xs text-fg-muted tabular-nums">
            {[formatBytes(f.size), f.finished ? t("player.watched") : null].filter(Boolean).join(" · ")}
          </p>
        </div>
        <Menu
          title={f.episode != null ? t("anime.episodeN", { n: f.episode }) : fileName(f)}
          trigger={
            <Button variant="ghost" size="icon" aria-label={t("common.more")} className="size-11 shrink-0">
              <MoreHorizontal />
            </Button>
          }
        >
          {!f.missing && (
            <MenuItem disabled={mark.isPending} onSelect={() => mark.mutate({ ids: [f.id], watched: !f.finished })}>
              {f.finished ? <RotateCcw /> : <Check />}
              {f.finished ? t("library.markUnwatched") : t("library.markWatched")}
            </MenuItem>
          )}
          <MenuItem danger disabled={remove.isPending} onSelect={f.trashPending ? retry : () => setConfirming(true)}>
            <Trash2 />
            {f.trashPending ? t("library.retryTrash") : `${t("library.delete")}…`}
          </MenuItem>
        </Menu>
        <DeleteFileSheet open={confirming} onOpenChange={setConfirming} onConfirm={() => remove.mutate({ id: f.id })} />
      </li>
    );
  }

  return (
    <li className={cn("flex items-center gap-4 px-4 py-2.5 transition-colors hover:bg-surface-3/50", f.missing && "opacity-50")}>
      <span className="w-16 shrink-0 text-[13px] font-medium tabular-nums">{f.episode != null ? t("anime.episodeN", { n: f.episode }) : "—"}</span>
      <p data-selectable className="min-w-0 flex-1 truncate text-[13px] text-fg-muted" title={f.path}>
        {fileLabel(f, t)}
      </p>
      <span className="shrink-0 text-xs text-fg-subtle tabular-nums">{formatBytes(f.size)}</span>
      {!f.missing && (
        <Tooltip content={f.finished ? t("library.markUnwatched") : t("library.markWatched")} side="top">
          <Button
            variant="ghost"
            size="icon"
            aria-label={f.finished ? t("library.markUnwatched") : t("library.markWatched")}
            aria-pressed={!!f.finished}
            disabled={mark.isPending}
            className={f.finished ? "text-success" : undefined}
            onClick={() => mark.mutate({ ids: [f.id], watched: !f.finished })}
          >
            <Check />
          </Button>
        </Tooltip>
      )}
      {f.trashPending ? (
        <Button size="sm" variant="outline" disabled={remove.isPending} onClick={retry}>
          {t("library.retryTrash")}
        </Button>
      ) : <ConfirmDialog
        danger
        title={t("library.deleteTitle")}
        description={t("library.deleteDesc")}
        confirmLabel={t("library.delete")}
        onConfirm={() => remove.mutate({ id: f.id })}
        trigger={
          <span>
            <Tooltip content={t("library.delete")} side="top">
              <Button variant="ghost" size="icon" aria-label={t("library.delete")} className="hover:text-danger">
                <Trash2 />
              </Button>
            </Tooltip>
          </span>
        }
      />}
    </li>
  );
}

/**
 * 单集抽屉（触屏）：点剧集格子打开，代替悬停提示。显示集名、放送日期、文件名 · 大小 · 进度，
 * 可播放 / 继续、标记已看、删除。番剧详情页与未识别本地番页共用
 */
export function EpisodeSheet({
  open,
  onOpenChange,
  title,
  airdate,
  aired = true,
  found,
  file,
  pb,
  onOnline,
}: {
  open: boolean;
  onOpenChange: (v: boolean) => void;
  /** 「第 N 集 · 集名」 */
  title: string;
  airdate?: string | null;
  aired?: boolean;
  found?: boolean;
  file?: MediaFile;
  pb: LibraryPlayback;
  /** 在线追番模式：没有本地文件的已播集在线选源播放 */
  onOnline?: () => void;
}) {
  const { t } = useTranslation();
  const mark = useSetWatched();
  const remove = useDeleteMediaFile();
  const [confirming, setConfirming] = useState(false);
  const resume = !!file && !file.finished && (file.position ?? 0) > 5;
  const status = file
    ? null
    : !aired
      ? t("anime.notAired")
      : found
        ? t("anime.releaseFound")
        : t("anime.notDownloadedYet");

  return (
    <>
      <Sheet open={open} onOpenChange={onOpenChange} title={title} description={airdate ? t("anime.airedOn", { date: airdate.replaceAll("-", ".") }) : undefined}>
        <div className="flex flex-col gap-3">
          {file ? (
            <div className="rounded-xl bg-surface-3/70 px-3.5 py-3">
              <p data-selectable className="text-sm break-all">
                {fileLabel(file, t)}
              </p>
              {!file.missing && <p className="mt-1 text-xs text-fg-muted tabular-nums">{fileMeta(file, t)}</p>}
            </div>
          ) : (
            <p className="rounded-xl bg-surface-3/70 px-3.5 py-3 text-sm text-fg-muted">{status}</p>
          )}
          {(!file || file.missing) && onOnline && aired && (
            <Button
              size="lg"
              variant="primary"
              className="h-12 w-full text-base"
              onClick={() => {
                onOpenChange(false);
                onOnline();
              }}
            >
              <Play className="fill-current" />
              {t("online.playOnline")}
            </Button>
          )}
          {file && !file.missing && (
            <Button
              size="lg"
              variant="primary"
              className="h-12 w-full text-base"
              disabled={!pb.canPlay}
              onClick={() => {
                onOpenChange(false);
                if (onOnline) onOnline();
                else pb.play(file);
              }}
            >
              <Play className="fill-current" />
              {file.episode == null ? t("player.play") : resume ? t("player.resumeEp", { n: file.episode }) : t("player.playEp", { n: file.episode })}
            </Button>
          )}
          {file && (
            <div className="flex flex-col">
              {!file.missing && (
                <SheetItem disabled={mark.isPending} onSelect={() => mark.mutate({ ids: [file.id], watched: !file.finished })}>
                  {file.finished ? <RotateCcw /> : <Check />}
                  {file.finished ? t("library.markUnwatched") : t("library.markWatched")}
                </SheetItem>
              )}
              <SheetItem
                danger
                disabled={remove.isPending}
                onSelect={() => {
                  if (file.trashPending) remove.mutate({ id: file.id, resumeOnly: true });
                  else setConfirming(true);
                }}
              >
                <Trash2 />
                {file.trashPending ? t("library.retryTrash") : `${t("library.delete")}…`}
              </SheetItem>
            </div>
          )}
        </div>
      </Sheet>
      {file && (
        <DeleteFileSheet
          open={confirming}
          onOpenChange={setConfirming}
          onConfirm={() => {
            onOpenChange(false);
            remove.mutate({ id: file.id });
          }}
        />
      )}
    </>
  );
}
