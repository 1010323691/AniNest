import type { TFunction } from "i18next";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Loader2, MonitorPlay, RefreshCw, Repeat, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useSettings } from "@/hooks/useSettings";
import { formatBytes, formatSpeed } from "@/lib/format";
import { cn } from "@/lib/utils";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { isDesktopLocal, mediaHref } from "@/services/runtime";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { SubtitleTrack } from "@/types/library";
import type { LeaseView, PlayCatalog } from "@/types/online";
import { PlayerControls, useControlsVisible } from "@/features/library/web-player-controls";
import { isMac, remuxMkv } from "@/features/library/player-route";
import { SUB_OFF } from "@/features/library/web-subtitles";
import { clientId, episodeLabel, useOnlinePlayer, useSourcePicker, type OnlineSession } from "./online-store";
import { closeOnlineSession, usePlayEpisode } from "./use-play-episode";

const SAVE_EVERY = 5;
/** 准备阶段轮询状态；可播后只按租约心跳间隔续约 */
const POLL_MS = 1500;
const HEARTBEAT_MS = 15_000;
/** 数据暂缺时的重连退避（毫秒）；用完仍不行才提示重试或换源 */
const RETRY_DELAYS = [1500, 3000, 6000, 10_000, 15_000, 20_000];

/** 浏览器能不能直接播这个封装：WebKit 播不了 MKV（在线来源没有完整文件，不能转封装成 HLS） */
function browserCanPlay(path: string): boolean {
  if (/\.mkv$/i.test(path)) return !remuxMkv;
  if (/\.(mp4|m4v|mov|webm)$/i.test(path)) return true;
  return !isMac;
}

const streamBase = (l: LeaseView) => mediaHref(`/api/stream/${l.playbackId}/${l.token}`);

/** 在线播放页：边下边播宿主的在线会话，进度写入剧集级记录 */
export function OnlinePlayer() {
  const session = useOnlinePlayer((s) => s.session);
  if (!session) return null;
  return <OnlineStage key={session.lease.playbackId} session={session} />;
}

function OnlineStage({ session }: { session: OnlineSession }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const settings = useSettings().data;
  const playEpisode = usePlayEpisode();
  const { ref } = session;
  const [lease, updateLease] = useState<LeaseView>(session.lease);
  // 以宿主采样值为基准，只用客户端单调时钟计时。忽略乱序心跳，连续回调也分配不同序号。
  const clock = useRef({ sample: session.lease.hostTimeUs, base: session.lease.hostTimeUs, at: performance.now(), last: 0 });
  const setLease = (next: LeaseView) => {
    const c = clock.current;
    if (next.hostTimeUs < c.sample) return;
    c.sample = next.hostTimeUs;
    const now = performance.now();
    // 延迟到达的心跳不能把时钟拨慢，避免刚做的本地操作挡住接下来的在线写回。
    c.base = Math.max(next.hostTimeUs, c.base + Math.floor((now - c.at) * 1000));
    c.at = now;
    updateLease(next);
  };
  const seqNow = () => {
    const c = clock.current;
    c.last = Math.max(c.last + 1, c.base + Math.floor((performance.now() - c.at) * 1000));
    return c.last;
  };
  const [expired, setExpired] = useState(false);
  const [src, setSrc] = useState<string | null>(null);
  const [waiting, setWaiting] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [unsupported, setUnsupported] = useState(false);
  const [webFull, setWebFull] = useState(false);
  const [isFull, setIsFull] = useState(false);
  const [sub, setSub] = useState<string>(SUB_OFF);
  const video = useRef<HTMLVideoElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const lastSaved = useRef(0);
  const retries = useRef(0);
  /** 最后一个确认过的播放位置：重连、换源后从这里接着播 */
  const lastPos = useRef<number | null>(ref.resumeAt ?? null);
  const handedOff = useRef(false);
  const catalog = useQuery<PlayCatalog>({ queryKey: queryKeys.playCatalog(ref.animeId), queryFn: () => ipc.getPlayCatalog(ref.animeId), staleTime: 30_000 }).data;
  const episode = catalog?.episodes.find((e) => e.key === ref.episodeKey);
  const resume = settings?.player.resumePlayback ?? true;
  const autoPlayNext = settings?.player.autoPlayNext ?? true;
  const controlsVisible = useControlsVisible(stage, video, lease.playbackId);
  const title = [episodeLabel(ref.episodeKey, t), episode?.title || ref.episodeTitle].filter(Boolean).join(" ");
  const ready = lease.phase === "ready" || lease.phase === "complete";
  const tracks: SubtitleTrack[] = lease.subtitles ?? [];
  const subTrack = tracks.find((x) => x.id === sub) ?? null;

  // 状态轮询兼心跳：准备阶段 1.5 秒一次，可播后按租约心跳间隔
  useEffect(() => {
    if (expired) return;
    let alive = true;
    const tick = () =>
      ipc.streamHeartbeat(lease.playbackId, clientId).then(
        (v) => alive && setLease(v),
        (e: AppError) => {
          if (!alive) return;
          if (e.key === "streamExpired") setExpired(true);
        },
      );
    const timer = setInterval(tick, ready ? HEARTBEAT_MS : POLL_MS);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  }, [lease.playbackId, ready, expired]);

  // 可播后再给播放器地址：初始化数据、起播窗口都已校验
  useEffect(() => {
    if (!ready || src || !lease.file) return;
    if (!browserCanPlay(lease.file.path)) {
      if (isDesktopLocal()) void toMpv(true);
      else setUnsupported(true);
      return;
    }
    if (isDesktopLocal() && (settings?.player.upscale || settings?.player.interpolation)) {
      void toMpv(false);
      return;
    }
    setSrc(`${streamBase(lease)}/media`);
    // toMpv 依赖的状态都在 lease 里
  }, [ready, src, lease.file]);

  // 默认字幕：第一条外挂文字字幕
  useEffect(() => {
    if (sub === SUB_OFF && tracks.length) setSub(tracks[0]?.id ?? SUB_OFF);
  }, [tracks.length]);

  // ASS 字幕交给 JASSUB 画（后备中文字体由宿主提供）
  useEffect(() => {
    const el = video.current;
    if (!el || !src || subTrack?.format !== "ass") return;
    let alive = true;
    let instance: { destroy: () => Promise<void> } | null = null;
    (async () => {
      const [{ default: JASSUB }, res] = await Promise.all([import("jassub"), fetch(`${streamBase(lease)}/subtitles/${encodeURIComponent(subTrack.id)}`)]);
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const subContent = await res.text();
      if (!alive) return;
      instance = new JASSUB({
        video: el,
        subContent,
        availableFonts: { "aninest-fallback": mediaHref("/api/fonts/fallback") },
        defaultFont: "aninest-fallback",
        queryFonts: false,
      });
    })().catch(() => alive && toast.error(t("player.subtitleFailed")));
    return () => {
      alive = false;
      void instance?.destroy().catch(() => {});
    };
  }, [src, subTrack?.id]);

  // 全屏状态同步
  useEffect(() => {
    const on = () => setIsFull(!!document.fullscreenElement && document.fullscreenElement === stage.current);
    document.addEventListener("fullscreenchange", on);
    return () => document.removeEventListener("fullscreenchange", on);
  }, []);

  const save = (finished: boolean) => {
    const v = video.current;
    if (!v || !Number.isFinite(v.currentTime) || (v.currentTime < 1 && !finished)) return Promise.resolve();
    lastSaved.current = v.currentTime;
    lastPos.current = v.currentTime;
    return ipc
      .saveEpisodeProgress(ref.animeId, ref.episodeKey, finished ? 0 : v.currentTime, Number.isFinite(v.duration) ? v.duration : null, finished, seqNow())
      .then(() => undefined)
      .catch(() => {});
  };

  const refreshProgress = () => {
    void qc.invalidateQueries({ queryKey: queryKeys.playCatalog(ref.animeId) });
    void qc.invalidateQueries({ queryKey: queryKeys.subscriptions });
  };

  const close = () => {
    void save(false).then(refreshProgress);
    closeOnlineSession();
  };

  // 离开页面（关闭标签页、刷新）时尽量释放；释放不到由宿主的租约超时回收
  useEffect(() => {
    const onHide = () => {
      if (document.visibilityState === "hidden") void save(false);
    };
    document.addEventListener("visibilitychange", onHide);
    return () => document.removeEventListener("visibilitychange", onHide);
  });

  /** 桌面本地：交给 mpv（租约原子转交，成功后由宿主管理心跳、进度与释放） */
  const toMpv = async (unsupportedHere: boolean) => {
    const state = await ipc.getPlayerState().catch(() => null);
    if (!state?.available) {
      setUnsupported(true);
      return;
    }
    await save(false);
    try {
      await ipc.playStreamExternal(lease.playbackId, clientId);
      handedOff.current = true;
      // 租约已归 mpv：只关页面，不释放
      useOnlinePlayer.setState({ session: null });
      if (unsupportedHere) toast.info(t("player.mpvHandoff"));
      void qc.invalidateQueries({ queryKey: ["player"] });
    } catch (e) {
      toast.error(t("player.failed"), (e as AppError).message);
      setUnsupported(true);
    }
  };

  /** 数据暂缺或连接中断：保留位置，按退避重连；超过上限才提示 */
  const reconnect = () => {
    const v = video.current;
    if (v && Number.isFinite(v.currentTime) && v.currentTime > 0) lastPos.current = v.currentTime;
    const delay = RETRY_DELAYS[retries.current];
    if (delay == null) {
      setFailure(t("online.stalled"));
      return;
    }
    retries.current += 1;
    setWaiting(true);
    setTimeout(() => {
      if (!video.current || expired) return;
      setSrc(`${streamBase(lease)}/media?r=${retries.current}`);
    }, delay);
  };

  const retryNow = () => {
    retries.current = 0;
    setFailure(null);
    reconnect();
  };

  const changeSource = async () => {
    const current = video.current;
    current?.pause();
    const resumeAt = current && Number.isFinite(current.currentTime) && current.currentTime > 0 ? current.currentTime : lastPos.current;
    await save(false);
    refreshProgress();
    if (useOnlinePlayer.getState().session !== session) return;
    closeOnlineSession();
    useSourcePicker.setState({ target: { ...ref, resumeAt: resumeAt ?? undefined } });
  };

  const nextEpisode = () => {
    if (!catalog) return null;
    const i = catalog.episodes.findIndex((e) => e.key === ref.episodeKey);
    const next = i >= 0 ? catalog.episodes.slice(i + 1).find((e) => e.aired && e.kind === episode?.kind) : null;
    return next ?? null;
  };
  const prevEpisode = () => {
    if (!catalog) return null;
    const i = catalog.episodes.findIndex((e) => e.key === ref.episodeKey);
    return i > 0 ? ([...catalog.episodes.slice(0, i)].reverse().find((e) => e.kind === episode?.kind) ?? null) : null;
  };
  const goTo = (key: string, episodeTitle: string) => {
    void save(false).then(() => {
      closeOnlineSession();
      playEpisode.mutate({ animeId: ref.animeId, episodeKey: key, animeTitle: ref.animeTitle, episodeTitle });
    });
  };
  const next = nextEpisode();
  const prev = prevEpisode();

  const ended = () => {
    void save(true).then(() => {
      void qc.invalidateQueries({ queryKey: ["play-catalog"] });
      if (autoPlayNext && next) goTo(next.key, next.title);
    });
  };

  const fullscreen = () => {
    if (!document.fullscreenEnabled) return setWebFull(!webFull);
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
    else void stage.current?.requestFullscreen().catch(() => {});
  };

  // 空格、方向键、F：与本地播放页一致
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const v = video.current;
      const typing = e.target instanceof Element && !!e.target.closest("input, textarea, select, [contenteditable], [role=listbox], [role=menu]");
      if (!v || e.altKey || e.ctrlKey || e.metaKey || typing) return;
      if (e.key === " " || e.key === "k") {
        e.preventDefault();
        if (v.paused || v.ended) void v.play().catch(() => {});
        else v.pause();
      } else if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
        e.preventDefault();
        v.currentTime = Math.max(0, v.currentTime + (e.key === "ArrowRight" ? 5 : -5));
      } else if (e.key === "f" || e.key === "F") {
        e.preventDefault();
        fullscreen();
      } else if (e.key === "Escape" && webFull && !document.fullscreenElement) {
        setWebFull(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const status = statusText(lease, t);
  const showOverlay = expired || !!failure || unsupported || lease.phase === "failed" || lease.phase === "selectFile" || !ready || waiting;

  return (
    <div role="dialog" aria-label={title} className="dark fixed inset-0 z-50 flex flex-col bg-black text-white">
      {!webFull && !isFull && (
        <header className="flex h-12 shrink-0 items-center gap-2 px-3 pt-[env(safe-area-inset-top)]">
          <Button variant="ghost" size="sm" className="text-white hover:bg-white/10" onClick={close} aria-label={t("common.close")}>
            <ArrowLeft />
          </Button>
          <div className="min-w-0 flex-1">
            <p className="truncate text-sm font-medium">{ref.animeTitle}</p>
            <p className="truncate text-xs text-white/60">
              {title}
              {lease.file && ` · ${lease.file.path.split("/").pop()}`}
            </p>
          </div>
          <span className="hidden text-xs text-white/60 tabular-nums sm:block">{t("online.peers", { peers: lease.peers, speed: formatSpeed(lease.downloadRate) })}</span>
          <Button variant="ghost" size="sm" className="text-white hover:bg-white/10" onClick={changeSource}>
            <Repeat />
            <span className="mobile:hidden">{t("online.changeSource")}</span>
          </Button>
        </header>
      )}
      <div ref={stage} className="relative min-h-0 flex-1 bg-black">
        {src && (
          <video
            ref={video}
            src={src}
            autoPlay
            playsInline
            className="size-full"
            onClick={(e) => {
              const v = e.currentTarget;
              if (v.paused || v.ended) void v.play().catch(() => {});
              else v.pause();
            }}
            onDoubleClick={fullscreen}
            onLoadedMetadata={(e) => {
              const el = e.currentTarget;
              const saved = episode?.progress;
              const start = lastPos.current ?? (resume && saved && !saved.finished ? saved.position : 0);
              // 换了版本时长不同：续播位置不超过新版本
              if (lastPos.current != null && start > 0 && Number.isFinite(el.duration)) {
                el.currentTime = Math.min(start, Math.max(0, el.duration - 1));
              } else if (start > 5 && Number.isFinite(el.duration) && start < el.duration - 10) {
                el.currentTime = start;
              }
            }}
            onWaiting={() => setWaiting(true)}
            onPlaying={() => {
              setWaiting(false);
              retries.current = 0;
            }}
            onCanPlay={() => setWaiting(false)}
            onTimeUpdate={(e) => {
              const now = e.currentTarget.currentTime;
              if (Math.abs(now - lastSaved.current) >= SAVE_EVERY) void save(false);
            }}
            onPause={() => void save(false)}
            onEnded={(e) => {
              // 数据中断时浏览器可能误报结束：离时长还远就当作暂缺重连
              const el = e.currentTarget;
              if (Number.isFinite(el.duration) && el.currentTime < el.duration - 3) return reconnect();
              ended();
            }}
            onError={(e) => {
              const code = e.currentTarget.error?.code;
              // 2：网络（暂缺、503、连接中止）——先看会话是否还在
              if (code === 2 || code === 1) {
                void ipc.streamHeartbeat(lease.playbackId, clientId).then(
                  (v) => {
                    setLease(v);
                    reconnect();
                  },
                  () => setExpired(true),
                );
                return;
              }
              // 3/4：解码或封装不支持——桌面本地交给 mpv，其余提示换源
              if (isDesktopLocal()) void toMpv(true);
              else setUnsupported(true);
            }}
          >
            {subTrack?.format === "vtt" && <track key={subTrack.id} kind="subtitles" src={`${streamBase(lease)}/subtitles/${encodeURIComponent(subTrack.id)}`} srcLang={subTrack.lang ?? undefined} label={subTrack.label} default />}
          </video>
        )}
        {showOverlay && (
          <div className="absolute inset-0 flex items-center justify-center p-4">
            <div role={failure || expired || unsupported || lease.phase === "failed" ? "alert" : "status"} className="w-[min(30rem,92vw)] rounded-xl bg-black/75 p-5 text-center text-[13px] backdrop-blur">
              {expired ? (
                <Overlay text={t("online.expired")} actions={<Button size="sm" variant="primary" onClick={changeSource}>{t("online.pickAgain")}</Button>} />
              ) : unsupported ? (
                <Overlay
                  text={t(isDesktopLocal() ? "online.unsupportedDesktop" : "online.unsupported")}
                  actions={
                    <>
                      {isDesktopLocal() && (
                        <Button size="sm" variant="secondary" onClick={() => void ipc.openMpvDownload()}>
                          <MonitorPlay />
                          {t("online.installMpv")}
                        </Button>
                      )}
                      <Button size="sm" variant="primary" onClick={changeSource}>{t("online.changeSource")}</Button>
                    </>
                  }
                />
              ) : lease.phase === "failed" || failure ? (
                <Overlay
                  text={failure ?? status}
                  actions={
                    <>
                      {failure && (
                        <Button size="sm" variant="secondary" onClick={retryNow}>
                          <RefreshCw />
                          {t("common.retry")}
                        </Button>
                      )}
                      <Button size="sm" variant="primary" onClick={changeSource}>{t("online.changeSource")}</Button>
                    </>
                  }
                />
              ) : lease.phase === "selectFile" ? (
                <FilePicker lease={lease} onPicked={setLease} />
              ) : (
                <div className="flex flex-col items-center gap-2">
                  <Loader2 className="size-6 animate-spin text-white/80" />
                  <p>{waiting && ready ? t("online.rebuffering") : status}</p>
                  <p className="text-xs text-white/60 tabular-nums">
                    {t("online.bufferInfo", { ahead: formatBytes(lease.bufferedAhead), speed: formatSpeed(lease.downloadRate), peers: lease.peers })}
                  </p>
                  {lease.reason && (
                    <Button size="sm" variant="secondary" className="mt-1" onClick={changeSource}>
                      <Repeat />
                      {t("online.changeSource")}
                    </Button>
                  )}
                </div>
              )}
            </div>
          </div>
        )}
        {src && (
          <PlayerControls
            video={video}
            mediaKey={lease.playbackId}
            visible={controlsVisible && !showOverlay}
            title={title}
            onPrev={prev ? () => goTo(prev.key, prev.title) : undefined}
            onNext={next ? () => goTo(next.key, next.title) : undefined}
            subtitles={tracks.length ? [{ value: SUB_OFF, label: t("player.subtitlesOff") }, ...tracks.map((s) => ({ value: s.id, label: s.label }))] : []}
            subtitle={sub}
            onSubtitle={setSub}
            theater={null}
            onTheater={() => {}}
            webFull={webFull}
            onWebFull={() => setWebFull(!webFull)}
            fullscreen={isFull}
            onFullscreen={document.fullscreenEnabled ? fullscreen : null}
            episodes={[]}
            currentId={-1}
            onPlayEpisode={() => {}}
          />
        )}
        {(webFull || isFull) && (
          <button
            aria-label={t("common.close")}
            className={cn("absolute top-3 right-3 z-10 flex size-9 items-center justify-center rounded-full bg-black/60 text-white transition-opacity hover:bg-black/80", !controlsVisible && "opacity-0")}
            onClick={() => (document.fullscreenElement ? void document.exitFullscreen() : setWebFull(false))}
          >
            <X className="size-4" />
          </button>
        )}
      </div>
    </div>
  );
}

function Overlay({ text, actions }: { text: string; actions: ReactNode }) {
  return (
    <div className="flex flex-col items-center gap-3">
      <p>{text}</p>
      <div className="flex flex-wrap justify-center gap-2">{actions}</div>
    </div>
  );
}

/** 合集里有多个可能的文件：列出文件名、大小与推断集号，由用户确认（不按文件顺序猜） */
function FilePicker({ lease, onPicked }: { lease: LeaseView; onPicked: (v: LeaseView) => void }) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  return (
    <div className="flex flex-col gap-3 text-left">
      <p className="text-center">{t("online.selectFile")}</p>
      <ul className="flex max-h-[50vh] flex-col gap-1 overflow-y-auto">
        {lease.options.map((o) => (
          <li key={o.index}>
            <button
              disabled={busy}
              className="flex w-full items-center gap-2 rounded-md px-2 py-2 text-left hover:bg-white/10 disabled:opacity-50"
              onClick={() => {
                setBusy(true);
                ipc.confirmStreamFile(lease.playbackId, clientId, o.index).then(onPicked, (e: AppError) => toast.error(t("online.startFailed"), e.message)).finally(() => setBusy(false));
              }}
            >
              <span className="min-w-0 flex-1 truncate text-xs">{o.path}</span>
              {o.episode != null && <span className="shrink-0 text-[11px] text-white/60">{t("anime.episodeN", { n: o.episode })}</span>}
              <span className="shrink-0 text-[11px] text-white/60 tabular-nums">{formatBytes(o.size)}</span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}

function statusText(l: LeaseView, t: TFunction): string {
  if (l.phase === "failed") {
    switch (l.reason) {
      case "metadataNoPeers":
        return t("online.reason.metadataNoPeers");
      case "metadataTimeout":
        return t("online.reason.metadataTimeout");
      case "badTorrent":
        return t("online.reason.badTorrent");
      case "cacheFull":
        return t("online.reason.cacheFull");
      case "noVideo":
        return t("online.reason.noVideo");
      default:
        return l.message || t("online.reason.other");
    }
  }
  if (l.phase === "metadata") return t("online.phase.metadata");
  if (l.phase === "buffering") {
    if (l.reason === "noPeers") return t("online.reason.noPeers");
    if (l.reason === "stalled") return t("online.reason.stalled");
    return t("online.phase.buffering");
  }
  return t("online.phase.preparing");
}
