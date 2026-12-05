import { useEffect, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Check, CheckCheck, Download, FolderCog, Play, RefreshCw, RotateCcw, Trash2 } from "lucide-react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { Tooltip } from "@/components/ui/tooltip";
import { usePlay, usePlayerState } from "@/hooks/usePlayer";
import { formatBytes, formatDuration } from "@/lib/format";
import { ipc } from "@/services/ipc";
import { isTauri } from "@/services/runtime";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { MediaFile } from "@/types/library";
import { cn } from "@/lib/utils";

export const fileName = (f: MediaFile) => f.path.split(/[\\/]/).pop() ?? f.path;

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
  const list = files.data ?? [];
  const playable = list.filter((f) => !f.missing);
  return {
    files,
    list,
    next: resumeTarget(playable),
    available: !!player.data?.available,
    unavailable: !!player.data && !player.data.available,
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

/** 头部操作：播放 / 继续下一集、管理文件、播放器不可用提示 */
export function PlaybackActions({ pb, managing, onManage }: { pb: LibraryPlayback; managing: boolean; onManage: () => void }) {
  const { t } = useTranslation();
  const next = pb.next;
  if (!pb.list.length) return null;
  return (
    <>
      <Button size="lg" variant="primary" disabled={!next || !pb.canPlay} onClick={() => next && pb.play(next)}>
        <Play className="fill-current" />
        {next?.episode == null
          ? t("player.play")
          : (next.position ?? 0) > 5
            ? t("player.resumeEp", { n: next.episode })
            : t("player.playEp", { n: next.episode })}
      </Button>
      <Button size="lg" variant={managing ? "secondary" : "ghost"} onClick={onManage}>
        <FolderCog />
        {managing ? t("library.doneManaging") : t("library.manageFiles")}
      </Button>
      {pb.unavailable && <PlayerMissing />}
    </>
  );
}

/** 找不到 mpv（macOS 没有随应用分发）：说明、打开 mpv 官网安装页、装好后重新检测 */
function PlayerMissing() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const isMac = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform || navigator.userAgent);
  return (
    <>
      <Tooltip side="bottom" content={<span className="block max-w-80">{t(isMac ? "player.unavailableMac" : "player.unavailable")}</span>}>
        <span role="status" tabIndex={0} className="flex h-11 cursor-help items-center gap-1.5 rounded-md bg-warning/10 px-3 text-[13px] text-warning">
          <AlertTriangle className="size-4" />
          {t("player.unavailableShort")}
        </span>
      </Tooltip>
      {isTauri && isMac && (
        <Button size="lg" variant="outline" onClick={() => void ipc.openMpvDownload().catch((e: AppError) => toast.error(t("common.errorTitle"), e.message))}>
          <Download />
          {t("player.getMpv")}
        </Button>
      )}
      <Button size="lg" variant="ghost" onClick={() => void qc.invalidateQueries({ queryKey: ["player"] })}>
        <RefreshCw />
        {t("player.recheck")}
      </Button>
    </>
  );
}

/** 本地文件的说明：文件名 · 大小 · 观看进度 */
export function fileDetail(f: MediaFile, t: TFunction) {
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
}) {
  const { t } = useTranslation();
  const pct = file?.duration && file.position && !file.finished ? file.position / file.duration : 0;
  const base = cn(
    "relative flex h-11 items-center justify-center overflow-hidden rounded-md text-[13px] tabular-nums ring-1 transition-colors",
    wide && "justify-start gap-2 px-3",
  );
  const content = <span className={cn(wide && "truncate")}>{label}</span>;

  if (!file) {
    return (
      <Tooltip side="top" content={tooltip}>
        <div className={cn(base, found ? "bg-surface-2 font-medium text-accent ring-accent/25" : "bg-surface-2 text-fg-muted ring-border", !aired && "opacity-40")}>{content}</div>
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
            playing
              ? "bg-accent font-semibold text-accent-fg ring-accent"
              : file.finished
                ? "bg-accent-soft/50 text-accent/70 ring-accent/20 enabled:hover:bg-accent-soft enabled:hover:text-accent"
                : "bg-accent-soft font-semibold text-accent ring-accent/30 enabled:hover:bg-accent enabled:hover:text-accent-fg",
            isNext && !playing && "ring-2 ring-accent",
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
export function OtherFiles({ title, files, pb }: { title: string; files: MediaFile[]; pb: LibraryPlayback }) {
  const { t } = useTranslation();
  if (!files.length) return null;
  return (
    <section>
      <h2 className="mb-3 text-[15px] font-semibold">{title}</h2>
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
function useSetWatched() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  return useMutation<void, AppError, { ids: number[]; watched: boolean }>({
    mutationFn: ({ ids, watched }) => ipc.setWatched(ids, watched),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["library-files"] });
      void qc.invalidateQueries({ queryKey: queryKeys.library });
    },
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });
}

/** 管理文件：查看文件名、大小，标记已看 / 未看，删除单集 */
export function FileList({ files }: { files: MediaFile[] }) {
  const { t } = useTranslation();
  const mark = useSetWatched();
  const present = files.filter((f) => !f.missing);
  const allWatched = present.length > 0 && present.every((f) => f.finished);
  return (
    <section>
      <div className="mb-3 flex items-center justify-between gap-4">
        <h2 className="text-[15px] font-semibold">{t("library.manageFiles")}</h2>
        {present.length > 0 && (
          <Button variant="ghost" size="sm" disabled={mark.isPending} onClick={() => mark.mutate({ ids: present.map((f) => f.id), watched: !allWatched })}>
            {allWatched ? <RotateCcw /> : <CheckCheck />}
            {allWatched ? t("library.markAllUnwatched") : t("library.markAllWatched")}
          </Button>
        )}
      </div>
      <ul className="divide-y divide-border overflow-hidden rounded-xl border border-border bg-surface-2 shadow-card">
        {files.map((f) => (
          <FileRow key={f.id} file={f} />
        ))}
      </ul>
    </section>
  );
}

function FileRow({ file: f }: { file: MediaFile }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const mark = useSetWatched();
  const remove = useMutation<void, AppError>({
    mutationFn: () => ipc.deleteMediaFile(f.id),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["library-files"] });
      void qc.invalidateQueries({ queryKey: queryKeys.library });
      toast.info(t("library.deleted"));
    },
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });

  return (
    <li className={cn("flex items-center gap-4 px-4 py-2.5 transition-colors hover:bg-surface-3/50", f.missing && "opacity-50")}>
      <span className="w-16 shrink-0 text-[13px] font-medium tabular-nums">{f.episode != null ? t("anime.episodeN", { n: f.episode }) : "—"}</span>
      <p data-selectable className="min-w-0 flex-1 truncate text-[13px] text-fg-muted" title={f.path}>
        {f.missing ? t("library.fileMissing") : fileName(f)}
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
      <ConfirmDialog
        danger
        title={t("library.deleteTitle")}
        description={t("library.deleteDesc")}
        confirmLabel={t("library.delete")}
        onConfirm={() => remove.mutate()}
        trigger={
          <span>
            <Tooltip content={t("library.delete")} side="top">
              <Button variant="ghost" size="icon" aria-label={t("library.delete")} className="hover:text-danger">
                <Trash2 />
              </Button>
            </Tooltip>
          </span>
        }
      />
    </li>
  );
}
