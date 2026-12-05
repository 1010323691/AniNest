import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, ChevronsRight, Link2, Maximize, SkipBack, SkipForward, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/select";
import { ipc } from "@/services/ipc";
import { mediaUrl } from "@/services/runtime";
import { useSettings } from "@/hooks/useSettings";
import type { MediaFile, SkipTimes } from "@/types/library";
import { SUB_OFF, rememberSubtitle, subtitleUrl, useAssRenderer, useSubtitleTracks } from "./web-subtitles";

const SAVE_EVERY = 5;
type SkipKind = "op" | "ed";

/** 当前播放位置落在哪个区间里（离终点不到 1 秒的不算，跳过后不会再次命中） */
function regionAt(skip: SkipTimes | null, t: number): SkipKind | null {
  for (const kind of ["op", "ed"] as const) {
    const r = skip?.[kind];
    if (r && t >= r[0] && t < r[1] - 1) return kind;
  }
  return null;
}

/** 网页版正在播放的剧集（桌面版用独立的 mpv 窗口） */
export const useWebPlayer = create<{ file: MediaFile | null }>(() => ({ file: null }));

function copyByCommand(text: string): boolean {
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.appendChild(area);
  area.select();
  let ok = false;
  try {
    ok = document.execCommand("copy");
  } catch {
    ok = false;
  }
  area.remove();
  if (!ok) window.prompt("", text);
  return ok;
}

/** 网页版播放器：浏览器直接播放媒体库文件，定期回报进度。编码浏览器不支持时可复制链接交给外部播放器 */
export function WebPlayer() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const file = useWebPlayer((s) => s.file);
  const video = useRef<HTMLVideoElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const lastSaved = useRef(0);
  const [failed, setFailed] = useState(false);
  const [copied, setCopied] = useState(false);
  const settings = useSettings().data;
  const autoSkip = settings?.player.autoSkip ?? false;
  // 与桌面版一致：遵循「自动播放下一集」「从上次位置继续播放」设置
  const autoPlayNext = settings?.player.autoPlayNext ?? true;
  const resume = settings?.player.resumePlayback ?? true;
  const subs = useSubtitleTracks(file, settings?.subscription.subtitleLanguage ?? "zh-Hans");
  const subTrack = subs.tracks.find((t) => t.id === subs.selected) ?? null;
  const assState = useAssRenderer(video, file, subTrack);
  // 外部播放器用带签名、有时效的链接，不需要输入密码；打开时先取好，复制时不用再等网络（剪贴板要求在点击时同步写入）
  const link = useQuery({ queryKey: ["media-link", file?.id], queryFn: () => ipc.mediaLink(file?.id ?? 0), enabled: !!file, staleTime: 60 * 60 * 1000 }).data;
  // 片头片尾：播放器读到时长后查询；每个区间只自动跳一次，往回拖进去想看时不再跳
  const [skip, setSkip] = useState<SkipTimes | null>(null);
  const [region, setRegion] = useState<SkipKind | null>(null);
  const [notice, setNotice] = useState<SkipKind | null>(null);
  const autoSkipped = useRef(new Set<SkipKind>());

  useEffect(() => {
    setFailed(false);
    setCopied(false);
    setSkip(null);
    setRegion(null);
    setNotice(null);
    autoSkipped.current.clear();
    lastSaved.current = 0;
  }, [file]);

  // 原生控件的全屏只全屏 <video>，叠在上面的跳过按钮会看不到：隐藏原生全屏，改用全屏整个播放区域的按钮
  const canFullscreen = typeof document !== "undefined" && document.fullscreenEnabled;
  const fullscreen = () => {
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
    else void stage.current?.requestFullscreen().catch(() => {});
  };

  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 6000);
    return () => clearTimeout(timer);
  }, [copied]);

  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => setNotice(null), 2500);
    return () => clearTimeout(timer);
  }, [notice]);

  if (!file) return null;

  const save = (finished: boolean): Promise<void> => {
    const v = video.current;
    if (!v || !Number.isFinite(v.currentTime) || (v.currentTime < 1 && !finished)) return Promise.resolve();
    lastSaved.current = v.currentTime;
    return ipc.savePlayback(file.id, finished ? 0 : v.currentTime, Number.isFinite(v.duration) ? v.duration : null, finished);
  };
  /** 换到同一部番的上一集 / 下一集；没有时返回 false */
  const go = async (forward: boolean): Promise<boolean> => {
    const target = await ipc.adjacentMedia(file.id, forward).catch(() => null);
    if (!target) return false;
    useWebPlayer.setState({ file: target });
    void qc.invalidateQueries({ queryKey: ["library-files"] });
    return true;
  };
  const switchTo = (forward: boolean) => {
    void save(false)
      .catch(() => {})
      .then(() => go(forward));
  };
  const ended = () => {
    void save(true)
      .catch(() => {})
      .then(async () => {
        if (autoPlayNext && (await go(true))) return;
        void qc.invalidateQueries({ queryKey: ["library"] });
        void qc.invalidateQueries({ queryKey: ["library-files"] });
      });
  };
  const chooseSubtitle = (id: string) => {
    subs.setSelected(id);
    rememberSubtitle(file, subs.tracks.find((t) => t.id === id) ?? null);
  };
  const close = () => {
    // 等最后一次进度保存完再刷新：媒体库排序与「继续」的集数都取决于它
    const saved = save(false).catch(() => {});
    useWebPlayer.setState({ file: null });
    void saved.then(() => {
      void qc.invalidateQueries({ queryKey: ["library"] });
      void qc.invalidateQueries({ queryKey: ["library-files"] });
    });
  };
  const skipTo = (kind: SkipKind) => {
    const v = video.current;
    const r = skip?.[kind];
    if (v && r) v.currentTime = Math.min(r[1], Number.isFinite(v.duration) ? v.duration : r[1]);
    setRegion(null);
  };
  const copy = () => {
    const url = link ? `${window.location.origin}${link}` : mediaUrl(file.id);
    // 局域网 http 访问不是安全上下文，没有 navigator.clipboard：退回到选中文本再复制
    if (navigator.clipboard) {
      void navigator.clipboard.writeText(url).then(() => setCopied(true), () => setCopied(copyByCommand(url)));
    } else {
      setCopied(copyByCommand(url));
    }
  };

  return (
    <div role="dialog" aria-label={file.title} className="fixed inset-0 z-50 flex flex-col bg-black">
      <div className="flex h-12 shrink-0 items-center gap-3 px-4 text-white">
        <p className="min-w-0 flex-1 truncate text-sm">
          {file.title}
          {file.episode != null && <span className="ml-2 text-white/60">{t("anime.episodeN", { n: file.episode })}</span>}
        </p>
        {subs.tracks.length > 0 && (
          <Select
            aria-label={t("player.subtitles")}
            value={subs.selected}
            onChange={chooseSubtitle}
            className="h-8 max-w-56 min-w-28 border-white/20 bg-white/5 text-white hover:bg-white/10"
            options={[
              { value: SUB_OFF, label: t("player.subtitlesOff") },
              ...subs.tracks.map((s) => ({ value: s.id, label: s.embedded ? t("player.subtitleEmbedded", { label: s.label }) : s.label })),
            ]}
          />
        )}
        {file.episode != null && (
          <>
            <button aria-label={t("player.prevEpisode")} title={t("player.prevEpisode")} className="flex size-9 items-center justify-center rounded-md hover:bg-white/10" onClick={() => switchTo(false)}>
              <SkipBack className="size-5" />
            </button>
            <button aria-label={t("player.nextEpisode")} title={t("player.nextEpisode")} className="flex size-9 items-center justify-center rounded-md hover:bg-white/10" onClick={() => switchTo(true)}>
              <SkipForward className="size-5" />
            </button>
          </>
        )}
        <Button variant="ghost" size="sm" className="w-36 justify-center text-white hover:bg-white/10" onClick={copy}>
          {copied ? <Check /> : <Link2 />}
          {copied ? t("player.linkCopied") : t("player.copyLink")}
        </Button>
        {canFullscreen && (
          <button aria-label={t("player.fullscreen")} className="flex size-9 items-center justify-center rounded-md hover:bg-white/10" onClick={fullscreen}>
            <Maximize className="size-5" />
          </button>
        )}
        <button aria-label={t("common.dismiss")} className="flex size-9 items-center justify-center rounded-md hover:bg-white/10" onClick={close}>
          <X className="size-5" />
        </button>
      </div>
      <div ref={stage} className="relative min-h-0 flex-1 bg-black">
        <video
          ref={video}
          key={file.id}
          src={mediaUrl(file.id)}
          controls
          // 全屏用顶栏的按钮（全屏整个播放区域，跳过按钮才看得到）；浏览器不支持时保留原生全屏
          controlsList={canFullscreen ? "nofullscreen" : undefined}
          autoPlay
          className="size-full"
          onLoadedMetadata={(e) => {
            // 看完后重看中途关闭也会留下进度：与桌面版一致，有进度就从那里继续
            const start = file.position ?? 0;
            if (resume && start > 5) e.currentTarget.currentTime = start;
            const id = file.id;
            const duration = e.currentTarget.duration;
            if (Number.isFinite(duration)) {
              ipc
                .getSkipTimes(id, duration)
                .then((s) => useWebPlayer.getState().file?.id === id && setSkip(s))
                .catch(() => {});
            }
          }}
          onTimeUpdate={(e) => {
            const now = e.currentTarget.currentTime;
            if (Math.abs(now - lastSaved.current) >= SAVE_EVERY) void save(false);
            const at = regionAt(skip, now);
            if (at && autoSkip && !autoSkipped.current.has(at)) {
              autoSkipped.current.add(at);
              setNotice(at);
              skipTo(at);
            } else if (at !== region) {
              setRegion(at);
            }
          }}
          onPause={() => void save(false)}
          onEnded={ended}
          onError={() => setFailed(true)}
        >
          {subTrack?.format === "vtt" && <track key={subTrack.id} kind="subtitles" src={subtitleUrl(file.id, subTrack.id)} srcLang={subTrack.lang ?? undefined} label={subTrack.label} default />}
        </video>
        {assState !== "idle" && !failed && (
          <div role="status" className="pointer-events-none absolute bottom-20 left-1/2 -translate-x-1/2 rounded-md bg-black/70 px-3 py-1.5 text-[13px] text-white">
            {t(assState === "loading" ? "player.subtitleLoading" : "player.subtitleFailed")}
          </div>
        )}
        {region && !failed && (
          <Button variant="secondary" className="absolute right-6 bottom-20 bg-black/70 text-white hover:bg-black/85" onClick={() => skipTo(region)}>
            <ChevronsRight />
            {t(region === "op" ? "player.skipOp" : "player.skipEd")}
          </Button>
        )}
        {notice && (
          <div role="status" className="pointer-events-none absolute top-4 left-1/2 -translate-x-1/2 rounded-md bg-black/70 px-3 py-1.5 text-[13px] text-white">
            {t(notice === "op" ? "player.skippedOp" : "player.skippedEd")}
          </div>
        )}
        {copied && link && (
          <div role="status" className="absolute inset-x-0 top-4 mx-auto w-[min(32rem,90vw)] rounded-md bg-black/70 px-3 py-1.5 text-center text-[13px] text-white">
            {t("player.linkExpires")}
          </div>
        )}
        {failed && (
          <div role="alert" className="absolute inset-x-0 top-1/2 mx-auto w-[min(28rem,90vw)] -translate-y-1/2 rounded-xl bg-surface-2 p-5 text-center text-[13px]">
            <p>{t("player.webUnsupported")}</p>
            <Button className="mt-3" variant="primary" size="sm" onClick={copy}>
              <Link2 />
              {copied ? t("player.linkCopied") : t("player.copyLink")}
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}
