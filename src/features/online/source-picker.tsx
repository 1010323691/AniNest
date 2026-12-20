import { useMobilePolicy, mobilePolicy } from "@/services/mobile-policy";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Captions, Layers, Loader2, Monitor, RefreshCw, Star } from "lucide-react";
import { createPortal } from "react-dom";
import { Dialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { usePlay } from "@/hooks/usePlayer";
import { useSettings } from "@/hooks/useSettings";
import { subtitleLabel } from "@/components/anime/group-version-list";
import type { Release } from "@/types/anime";
import { formatBytes, formatRelative } from "@/lib/format";
import { sheetActionsOnMobile, sheetOnMobile } from "@/lib/mobile";
import { cn } from "@/lib/utils";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { isAndroid, isDesktopLocal } from "@/services/runtime";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { Candidate, CandidateList, PlayTarget, ProbeItem, StreamStart } from "@/types/online";
import { clientId, episodeLabel, newIdemKey, pickerHistory, useSourcePicker, type OnlineSession, type EpisodeRef } from "./online-store";
import { beginSelection, useWebPlayer } from "../library/player-state";
import { FilePicker, browserCanPlay, streamBase } from "./online-media";
import { ProbeDetails, ProbeToolbar, useSourcePortal, useSourceProbe } from "./source-probe";
import { candidatesKey, localFile } from "./episode-source";

// 页面卸载（刷新、离开）时播放页会 open(null) 连带关掉选源，这时不要再后退。
// 在模块加载时就挂上，保证排在播放页的 pagehide 监听之前。
let leaving = false;
if (typeof window !== "undefined") {
  window.addEventListener("pagehide", () => { leaving = true; });
  window.addEventListener("pageshow", () => { leaving = false; });
}

/**
 * 选源面板：一集在所有启用站点与自定义 RSS 上查到、能解释为本集的 BT 版本。
 * 可选小流量测速；用户选了才建在线会话。宿主创建前再查一次正式文件，期间入库了就直接本地播放
 */
export function SourcePicker() {
  const { t, i18n } = useTranslation();
  const qc = useQueryClient();
  const target = useSourcePicker((s) => s.target);
  const portal = useSourcePortal();
  const play = usePlay();
  const settings = useSettings().data;
  const nativeTransfer = useRef(false);
  const pendingRef = useRef<OnlineSession | null>(null);
  const [pending, setPending] = useState<OnlineSession | null>(null);
  const discard = () => {
    const item = pendingRef.current;
    pendingRef.current = null;
    setPending(null);
    if (item) void ipc.releaseStream(item.lease.playbackId, clientId).catch(() => {});
  };
  useEffect(() => {
    const unsubscribe = useSourcePicker.subscribe((next, prev) => {
      if (next.target !== prev.target) discard();
    });
    return () => { unsubscribe(); discard(); };
  }, []);
  // 详情页打开选源时压的历史记录：取消或关掉选源就撤掉；打开了播放页就留给播放页接管；右滑返回则关掉选源
  useEffect(() => {
    let unwinding: ReturnType<typeof setTimeout> | undefined;
    const unsubscribe = useSourcePicker.subscribe((next, prev) => {
      if (next.target || !prev.target || !pickerHistory.pushed || useWebPlayer.getState().source) return;
      pickerHistory.pushed = false;
      // 页面正在卸载（刷新、离开）时不再后退
      if (leaving) return;
      pickerHistory.ignorePop = true;
      // 那次 popstate 万一没来，也别让标志一直挡住之后的压记录
      clearTimeout(unwinding);
      unwinding = setTimeout(() => { pickerHistory.ignorePop = false; }, 1000);
      window.history.back();
    });
    const onShow = () => {
      pickerHistory.pushed = false;
      pickerHistory.ignorePop = false;
    };
    const onPop = () => {
      if (pickerHistory.ignorePop) {
        pickerHistory.ignorePop = false;
        clearTimeout(unwinding);
        return;
      }
      if (!pickerHistory.pushed) return;
      pickerHistory.pushed = false;
      // 已选好源、播放页还没接管时被撤掉：交给播放页自己再压
      if (useWebPlayer.getState().source) return;
      beginSelection();
      useSourcePicker.setState({ target: null });
    };
    window.addEventListener("popstate", onPop);
    window.addEventListener("pageshow", onShow);
    return () => {
      unsubscribe();
      clearTimeout(unwinding);
      window.removeEventListener("popstate", onPop);
      window.removeEventListener("pageshow", onShow);
    };
  }, []);
  const close = () => {
    if (nativeTransfer.current) return;
    beginSelection();
    useSourcePicker.setState({ target: null });
  };
  const key = target ? candidatesKey(target.animeId, target.episodeKey, target.fallbackMediaId) : ["episode-candidates", "none"];
  // 连续取进度失败的次数（成功即清零）。TanStack 的 failureCount 在 retry: false 下每次取数都会重置，不能用来计连续失败
  const pollFailures = useRef(0);
  useEffect(() => { pollFailures.current = 0; }, [target]);
  const query = useQuery<PlayTarget, AppError>({
    queryKey: key,
    queryFn: async () => {
      try {
        const result = await ipc.getEpisodeTarget(target?.animeId ?? 0, target?.episodeKey ?? "", false, target?.fallbackMediaId);
        pollFailures.current = 0;
        return result;
      } catch (e) {
        pollFailures.current++;
        throw e;
      }
    },
    enabled: !!target,
    staleTime: 0,
    // 首次最多等 3 秒，其余来源在宿主后台继续查：结果未完成时每秒取一次进度，新资源补进列表。
    // 窗口在后台时暂停轮询（仅前台活动）
    // 连续 3 次取进度失败就停下显示错误，不无限轮询
    refetchInterval: (q) => (q.state.data?.kind === "candidates" && q.state.data.pending && pollFailures.current < 3 ? 1000 : false),
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    retry: false,
  });
  const refresh = useMutation<PlayTarget, AppError, EpisodeRef>({
    mutationFn: (ref) => ipc.getEpisodeTarget(ref.animeId, ref.episodeKey, true, ref.fallbackMediaId),
    onSuccess: (data, ref) => {
      pollFailures.current = 0;
      if (useSourcePicker.getState().target === ref) qc.setQueryData(candidatesKey(ref.animeId, ref.episodeKey, ref.fallbackMediaId), data);
    },
    onError: (e, ref) => {
      if (useSourcePicker.getState().target === ref) toast.error(t("online.targetFailed"), e.message);
    },
  });
  const refreshSources = () => { if (target) refresh.mutate(target); };
  const openLocal = async (mediaId: number) => {
    if (!target) return;
    const file = await localFile(target.animeId, mediaId);
    if (useSourcePicker.getState().target !== target) return;
    if (file) {
      play.mutate(file, { onError: () => { if (useSourcePicker.getState().target === target) close(); } });
    } else close();
  };
  // 轮询补全时保留已显示的列表，不切回加载状态；某次轮询失败也不清掉列表，下一次轮询再取
  const polling = query.data?.kind === "candidates" && !!query.data.pending && pollFailures.current < 3;
  const failed = query.isError && !polling;
  const searching = query.isPending || (query.isFetching && !polling) || (refresh.isPending && refresh.variables === target);
  const data = searching || failed ? undefined : query.data;
  const list: CandidateList | null = data?.kind === "candidates" ? data : null;
  const network = useMobilePolicy();
  const allowProbe = !network.metered || (network.allowed && network.probe);
  // 自动测速等全部来源返回后再开始，避免每补进一批资源就重新测一遍
  const probe = useSourceProbe(pending ? null : target, list?.candidates, allowProbe ? settings?.general.autoProbe : undefined, !!list && !list.pending);
  const start = useMutation<StreamStart, AppError, Candidate, typeof target>({
    onMutate: () => target,
    mutationFn: (c) => {
      return ipc.createStream(target?.animeId ?? 0, target?.episodeKey ?? "", c.id, clientId, newIdemKey(), target?.fallbackMediaId, probe.probeId());
    },
    onSuccess: async (res, c, request) => {
      if (!target || request !== useSourcePicker.getState().target) {
        if (res.kind === "stream") void ipc.releaseStream(res.lease.playbackId, clientId).catch(() => {});
        return;
      }
      if (res.kind === "local") return void openLocal(res.mediaId);
      if (isDesktopLocal()) {
        // mpv 退出时才写最后的断点。等待它关闭再挂载在线播放页，避免同时出声。
        try {
          await ipc.stopPlayer();
        } catch (e) {
          void ipc.releaseStream(res.lease.playbackId, clientId).catch(() => {});
          if (request === useSourcePicker.getState().target) toast.error(t("player.failed"), (e as AppError).message);
          return;
        }
        void qc.invalidateQueries({ queryKey: ["player"] });
        void qc.invalidateQueries({ queryKey: queryKeys.playCatalog(target.animeId) });
        if (request !== useSourcePicker.getState().target) {
          void ipc.releaseStream(res.lease.playbackId, clientId).catch(() => {});
          return;
        }
      }
      const session = { ref: target, candidateId: c.id, candidate: c, lease: res.lease };
      if (useWebPlayer.getState().source?.kind === "online") {
        discard();
        pendingRef.current = session;
        setPending(session);
      } else useWebPlayer.getState().open({ kind: "online", session });
    },
    onError: (e, _c, request) => {
      if (request !== useSourcePicker.getState().target) return;
      if (e.key === "candidateGone") refreshSources();
      toast.error(t("online.startFailed"), e.key === "cacheFull" ? t("online.reason.cacheFull") : e.message);
    },
  });

  useEffect(() => {
    if (!pending) return;
    const owner = pendingRef.current;
    let live = true;
    const timer = setInterval(() => {
      void ipc.streamHeartbeat(pending.lease.playbackId, clientId).then(lease => {
        if (live && pendingRef.current === owner) setPending(old => old && lease.hostTimeUs >= old.lease.hostTimeUs ? { ...old, lease } : old);
      }, (e: AppError) => {
        if (live && pendingRef.current === owner && e.key === "streamExpired") {
          toast.error(t("online.expired")); discard();
        }
      });
    }, 1500);
    return () => { live = false; clearInterval(timer); };
  }, [pending?.lease.playbackId]);
  const commit = () => {
    if (!pending || pendingRef.current?.lease.playbackId !== pending.lease.playbackId || useSourcePicker.getState().target !== pending.ref) return;
    pendingRef.current = null;
    useWebPlayer.getState().open({ kind: "online", session: pending });
  };
  const commitNative = async () => {
    if (!pending || nativeTransfer.current || pendingRef.current?.lease.playbackId !== pending.lease.playbackId) return;
    nativeTransfer.current = true;
    try {
      await ipc.playStreamExternal(pending.lease.playbackId, clientId);
      if (pendingRef.current?.lease.playbackId !== pending.lease.playbackId) return;
      pendingRef.current = null;
      useWebPlayer.getState().open(null);
      void qc.invalidateQueries({ queryKey: ["player"] });
    } catch (error) {
      toast.error(t("player.failed"), (error as AppError).message);
      discard();
    } finally {
      nativeTransfer.current = false;
    }
  };
  // 选源期间同集入库：宿主返回的是本地目标
  const localId = data?.kind === "local" ? data.mediaId : null;
  useEffect(() => {
    if (localId != null) void openLocal(localId);
    // openLocal 每次渲染都是新函数，只随目标变化触发
  }, [localId, target]);
  const title = target ? [target.animeTitle, episodeLabel(target.episodeKey, t), target.episodeTitle].filter(Boolean).join(" · ") : "";

  const stage = pending && document.querySelector("[data-player-stage]");
  if (pending && stage) return createPortal(
    <div role="dialog" aria-label={t("online.changeSource")} className="absolute inset-0 z-40 grid place-items-center overflow-auto bg-black/80 p-2 text-white">
      <div className="flex flex-col items-center gap-2">
        <ReplacementPreview session={pending} onReady={commit} onNative={isDesktopLocal() ? commitNative : undefined}
          enhance={!!(settings?.player.upscale || settings?.player.interpolation)} onDiscard={discard}
          onPicked={lease => setPending(old => old?.lease.playbackId === lease.playbackId ? { ...old, lease } : old)} />
        <Button variant="secondary" onClick={close}>{t("common.cancel")}</Button>
      </div>
    </div>, stage,
  );

  return (
    <Dialog.Root open={!!target} onOpenChange={(v) => !v && close()}>
      <Dialog.Portal container={portal}>
        <Dialog.Overlay data-source-overlay="" className="fixed inset-0 z-[60] animate-fade-in bg-black/50" />
        <Dialog.Content
          data-source-picker=""
          className={cn(
            "fixed top-1/2 left-1/2 z-[60] flex max-h-[min(84dvh,48rem)] w-[min(680px,94vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in flex-col rounded-xl border border-border-strong bg-surface-2 px-5 pt-5 pb-3 text-fg shadow-pop",
            sheetOnMobile,
            "mobile:overflow-hidden mobile:px-4 mobile:pt-5",
          )}
        >
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <Dialog.Title className="truncate text-base font-semibold mobile:text-[17px]">{t(localId != null ? "online.openLocal" : searching ? "online.searchTitle" : "online.pickTitle")}</Dialog.Title>
              <Dialog.Description className="mt-1 truncate text-[13px] text-fg-muted">{title}</Dialog.Description>
            </div>
            {!searching && localId == null && <Button variant="ghost" size="sm" disabled={start.isPending} onClick={refreshSources} aria-label={t("online.refresh")}>
              <RefreshCw className={cn(refresh.isPending && "animate-spin")} />
              <span className="mobile:hidden">{t("online.refresh")}</span>
            </Button>}
          </div>
          {list && (
            <p className="mt-2 text-xs text-fg-subtle">
              {t("online.fetchedAt", { when: formatRelative(new Date(list.fetchedAt * 1000).toISOString(), i18n.language) })}
              {list.sources.length > 0 && ` · ${t("online.sourcesOk", { ok: list.sources.filter((s) => s.ok).length, total: list.sources.length })}`}
            </p>
          )}
          {list && list.status !== "searching" && list.sources.some((s) => s.pending) && (
            <p role="status" className="mt-1 flex items-center gap-1.5 text-xs text-fg-subtle">
              <Loader2 aria-hidden className="size-3 shrink-0 animate-spin motion-reduce:animate-none" />
              {t("online.searchingMore", { count: list.sources.filter((s) => s.pending).length })}
            </p>
          )}
          {/* 还有来源在查时不提供手动测速：测速按完整列表进行，列表补全后再开始 */}
          {list && !list.pending && list.candidates.length > 0 && allowProbe && settings?.general.autoProbe != null && (
            <ProbeToolbar probe={probe} auto={settings.general.autoProbe} busy={start.isPending} />
          )}
          <div className="mt-3 min-h-0 flex-1 overflow-y-auto overscroll-contain py-0.5 [scrollbar-gutter:stable] [overflow-anchor:none]">
            {searching || localId != null ? (
              <div role="status" className="flex items-center gap-3 py-6 text-sm text-fg-muted">
                <Loader2 aria-hidden className="size-5 shrink-0 animate-spin text-accent motion-reduce:animate-none" />
                {t(localId != null ? "online.openLocal" : "online.searchHint")}
              </div>
            ) : failed ? (
              <StatusBox tone="danger" text={query.error?.message ?? ""} action={<Button size="sm" variant="secondary" onClick={() => void query.refetch()}>{t("common.retry")}</Button>} />
            ) : data?.kind === "libraryOnly" ? (
              <StatusBox text={t("online.libraryOnly")} />
            ) : list ? (
              <>
                {list.sources.length === 0 ? (
                  <StatusBox text={t("online.noSources")} />
                ) : list.status === "searching" ? (
                  <div role="status" className="flex items-center gap-3 py-6 text-sm text-fg-muted">
                    <Loader2 aria-hidden className="size-5 shrink-0 animate-spin text-accent motion-reduce:animate-none" />
                    {t("online.searching")}
                  </div>
                ) : list.status === "allFailed" ? (
                  <StatusBox tone="danger" text={t("online.allFailed")} action={<Button size="sm" variant="secondary" onClick={refreshSources}>{t("common.retry")}</Button>} />
                ) : list.status === "empty" ? (
                  <StatusBox text={t("online.empty")} />
                ) : list.status === "partial" ? (
                  <p className="mb-2 flex items-center gap-1.5 rounded-md bg-warning/10 px-3 py-2 text-xs text-warning">
                    <AlertTriangle className="size-3.5 shrink-0" />
                    {t("online.partial", { names: list.sources.filter((s) => !s.ok && !s.pending).map((s) => s.name).join("、") })}
                  </p>
                ) : null}
                <ul ref={probe.listRef} onPointerDownCapture={probe.holdOrder} className="relative isolate flex flex-col gap-2">
                  {probe.ordered.map((c) => (
                    <li key={c.id} data-source={c.id} className="@container relative">
                      <CandidateRow c={c} item={probe.items.get(c.id)} showPreference={probe.showPreference}
                        probing={probe.running || (allowProbe && !!settings?.general.autoProbe && !probe.snapshot && !probe.failed)}
                        busy={start.isPending} active={start.isPending && start.variables?.id === c.id} onPick={async () => {
                          if (network.metered && !network.allowed) {
                            if (!window.confirm(t("android.dataWarning"))) return;
                            await mobilePolicy("confirm", true);
                          }
                          if (target === useSourcePicker.getState().target) start.mutate(c);
                        }} />
                    </li>
                  ))}
                </ul>
              </>
            ) : null}
          </div>
          <div className={cn("mt-2 flex shrink-0 items-center justify-end gap-3 border-t border-border pt-2", sheetActionsOnMobile)}>
            <Dialog.Close asChild>
              <Button variant="ghost">{t("common.cancel")}</Button>
            </Dialog.Close>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** Keep the current stream until the replacement produces its first decodable frame. */
function ReplacementPreview({ session, onReady, onNative, enhance, onDiscard, onPicked }: {
  session: OnlineSession;
  onReady: () => void;
  onNative?: () => void;
  enhance: boolean;
  onDiscard: () => void;
  onPicked: (lease: OnlineSession["lease"]) => void;
}) {
  const { t } = useTranslation();
  const { lease } = session;
  if (lease.phase === "selectFile") return <FilePicker lease={lease} onPicked={onPicked} />;
  if (lease.phase === "failed" || lease.phase === "ended") {
    return <StatusBox tone="danger" text={lease.message || t("online.stalled")} action={<Button onClick={onDiscard}>{t("online.changeSource")}</Button>} />;
  }
  if (!lease.file || (lease.phase !== "ready" && lease.phase !== "complete")) return <p>{t("online.phase.buffering")}</p>;
  if (isAndroid) return <Button onClick={onReady}>{t("player.play")}</Button>;
  if (onNative && (enhance || !browserCanPlay(lease.file.path))) {
    return <Button onClick={onNative}>{t("player.play")}</Button>;
  }
  if (!browserCanPlay(lease.file.path)) {
    return <StatusBox text={t("online.unsupported")} action={<Button onClick={onDiscard}>{t("online.changeSource")}</Button>} />;
  }
  return (
    <div className="grid justify-items-center gap-2">
      <p>{t("online.phase.preparing")}</p>
      <video key={lease.playbackId} className="aspect-video max-h-32" autoPlay muted playsInline preload="auto"
        src={streamBase(lease) + "/media"}
        onLoadedMetadata={({ currentTarget: video }) => {
          if (session.ref.resumeAt && Number.isFinite(video.duration)) video.currentTime = Math.min(session.ref.resumeAt, Math.max(0, video.duration - 1));
        }}
        onCanPlay={({ currentTarget: video }) => { if (!video.seeking) onReady(); }}
        onSeeked={({ currentTarget: video }) => { if (video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) onReady(); }}
        onError={({ currentTarget: video }) => {
          if (onNative && (video.error?.code === 3 || video.error?.code === 4)) onNative();
          else { toast.error(t("online.unsupported")); onDiscard(); }
        }} />
    </div>
  );
}

function StatusBox({ text, tone, action }: { text: string; tone?: "danger"; action?: ReactNode }) {
  return (
    <div className="flex flex-col items-center gap-3 py-8 text-center">
      <p className={cn("max-w-md text-[13px]", tone === "danger" ? "text-danger" : "text-fg-muted")}>{text}</p>
      {action}
    </div>
  );
}

const RESOLUTION: Record<string, string> = { "2160p": "4K", "1080p": "1080P", "720p": "720P", "480p": "480P" };

/** 封装格式：发布标题里的扩展名或标记（MP4 / MKV），认不出时为空 */
function containerOf(title: string): string | null {
  const m = /\.(mp4|mkv)\b|[[\s(【](mp4|mkv)[\]\s)】]/i.exec(title);
  const ext = m?.[1] ?? m?.[2];
  return ext ? ext.toUpperCase() : null;
}

/** 字幕组集数区间：最多列三段，更多时只显示首尾 */
function episodeRanges(ranges: [number, number][] | undefined) {
  if (!ranges?.length) return null;
  const part = ([a, b]: [number, number]) => (a === b ? `${a}` : `${a}–${b}`);
  const full = ranges.map(part).join(", ");
  const first = ranges[0]![0], last = ranges.at(-1)![1];
  const short = ranges.length <= 3 ? full : `${first}–${last}…`;
  return { full, short };
}

function CandidateRow({ c, item, showPreference, probing, busy, active, onPick }: { c: Candidate; item?: ProbeItem; showPreference: boolean; probing: boolean; busy: boolean; active: boolean; onPick: () => void }) {
  const { t, i18n } = useTranslation();
  const settings = useSettings().data;
  const name = (id: string) => settings?.subscription.sites.find(site => site.id === id)?.name ?? id;
  const sites = [c.site ? name(c.site) : t("online.customFeed"), ...c.alsoOn.map(name)].join(" / ");
  const container = containerOf(c.title);
  const recommended = !item?.unsupported && (item?.recommended || (showPreference && c.recommended));
  const badge = item?.recommended && item.state === "history" ? t("probe.historyPick")
    : item?.recommended ? t("probe.best") : t("probe.preference");
  const chip = "inline-flex shrink-0 items-center gap-0.5 rounded-md px-1.5 py-0.5 text-[11px] font-medium leading-4";
  const neutral = cn(chip, "bg-surface-3 text-fg-muted");
  const fallback = probing ? c.trusted && c.matchState !== "needsReview" ? "pending" : "skipped" : undefined;
  const episodes = episodeRanges(c.groupEpisodes);
  return (
    <div className={cn(
        "relative flex w-full min-w-0 flex-col gap-1 rounded-xl border border-border bg-surface-2 px-3 py-2 text-left transition-colors hover:border-accent/55",
        busy && "opacity-60",
        recommended && "border-accent/35 bg-linear-to-r from-accent/[0.065] to-transparent",
      )}
    >
      <span className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-1">
        {active && <Loader2 aria-hidden className="size-4 shrink-0 animate-spin text-accent" />}
        <button disabled={busy} onClick={onPick} title={c.title}
          aria-busy={active} className="min-w-0 max-w-full cursor-pointer text-left after:absolute after:inset-0 after:rounded-xl focus-visible:outline-none focus-visible:after:ring-2 focus-visible:after:ring-inset focus-visible:after:ring-accent">
          <span className="block truncate text-[15px] leading-5 font-semibold text-fg">{c.group || t("online.unknownGroup")}</span>
        </button>
        {episodes && <span className={neutral} title={t("online.groupEpisodes", { list: episodes.full })}>{t("online.groupEpisodes", { list: episodes.short })}</span>}
        {c.matchState === "batch" && <span className={neutral}><Layers aria-hidden className="size-3" />{t("online.batch", { from: c.episode ?? "?", to: c.epTo ?? "?" })}</span>}
        {c.matchState === "needsReview" && <span className={cn(chip, "bg-warning/15 text-warning")}>{t("online.needsReview")}</span>}
        {!c.trusted && <span className={neutral}>{t("online.untrusted")}</span>}
        {(recommended || item || fallback) && (
          <span className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-1">
            {recommended && <span className={cn(chip, "rounded-full bg-accent text-accent-fg")}><Star aria-hidden className="size-3" />{badge}</span>}
            {item?.unsupported && <span className={cn(chip, "bg-warning/15 text-warning")}>{t("probe.unsupported")}</span>}
            <ProbeDetails item={item} fallback={fallback} title={c.group || t("online.unknownGroup")} />
          </span>
        )}
      </span>
      <span className="flex min-w-0 flex-wrap items-center gap-1">
        {c.resolution && (
          <span className={cn(chip, "bg-[#e7eff9] font-semibold text-[#405e84] dark:bg-[#29374b] dark:text-[#b5ccea]")}>
            <Monitor aria-hidden className="hidden size-3 @[390px]:block" />
            {RESOLUTION[c.resolution] ?? c.resolution.toUpperCase()}
          </span>
        )}
        <span className={cn(chip, "min-w-0 shrink bg-[#e4f1ed] text-[#32665c] dark:bg-[#233c39] dark:text-[#a4d4c7]")}>
          <Captions aria-hidden className="hidden size-3 shrink-0 @[390px]:block" />
          <span className="truncate">{subtitleLabel(t, c.subtitle, c.subFormat as Release["subFormat"])}</span>
        </span>
        {c.codec && <span className={cn(chip, "bg-[#efebf7] text-[#665281] dark:bg-[#393148] dark:text-[#d0bfe7]")}>{c.codec.toUpperCase()}</span>}
        {container && <span className={cn(chip, "bg-[#f6ede3] text-[#795a3a] dark:bg-[#41352c] dark:text-[#e6c6a5]")}>{container}</span>}
        {c.source && <span className={neutral}>{c.source.toUpperCase()}</span>}
        {c.version > 1 && <span className={neutral}>v{c.version}</span>}
        {c.size ? <span className="shrink-0 pl-0.5 text-xs text-fg-muted tabular-nums">{formatBytes(c.size)}</span> : null}
        <span className="ml-auto min-w-0 text-right text-xs text-fg-muted wrap-anywhere">
          {sites}{c.publishedAt && ` · ${formatRelative(c.publishedAt, i18n.language)}`}
        </span>
      </span>
    </div>
  );
}
