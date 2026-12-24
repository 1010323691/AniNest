import { pausePlayback, playbackPaused, togglePlayback } from "../online/stream-sync";
import { useMobilePolicy } from "@/services/mobile-policy";
import { PlaybackVideo } from "@/features/library/playback-video";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowUpToLine, ChevronsRight, Link2, PictureInPicture2, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { androidPixelLimit, playerHost, playerPresentation, standaloneStatusBar } from "./player-presentation";
import { beginSelection, useWebPlayer } from "./player-state";
import { catalogItem, type PlayerItem } from "./player-catalog";
import { OnlineMedia, type StreamActions } from "../online/online-media";
import { selectEpisodeSource } from "../online/episode-source";
import { useNextEpisode } from "../online/next-episode";
import { useAndroidFullscreen } from "../online/android-media";
import { pickerHistory, useSourcePicker, type EpisodeRef } from "../online/online-store";
import type { SubtitleTrack } from "@/types/library";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { isAndroid, externalMediaOrigin, isDesktopLocal, isRemoteBackend, isDesktopShell, mediaUrl } from "@/services/runtime";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import { useSettings } from "@/hooks/useSettings";
import { syncBrowserChrome } from "@/hooks/useApplyPreferences";
import type { MediaFile, SkipTimes } from "@/types/library";
import { SUB_OFF, rememberSubtitle, subtitleUrl, useAssRenderer, useSubtitleTracks } from "./web-subtitles";
import { DanmakuLayer } from "../danmaku/danmaku-layer";
import { useDanmakuPrefs } from "../danmaku/danmaku-prefs";
import { danmakuEpisodeKey, useDanmaku } from "../danmaku/use-danmaku";
import type { DanmakuMode } from "../danmaku/danmaku-layout";
import { DanmakuComposer } from "../danmaku/danmaku-composer";
import { DanmakuLoginPrompt } from "../danmaku/danmaku-login-prompt";
import { useCloudStatus } from "@/hooks/useCloudStatus";
import { PlayerControls, useControlsVisible } from "./web-player-controls";
import { PlayerHeader } from "./web-player-header";
import { EpisodePanel, MediaInfo, NowPlaying, episodeSlots, usePlayerLayout, type PlayerLayout } from "./web-player-parts";
import { needsMpv, useHlsJs, usePlayback } from "./player-route";
import { COMPOSE_ROW, GestureLayer, MobilePlayerInfo, TouchControls, useBrightness, useTouchControls, type TouchPanel } from "./web-player-touch";
import { useSetWatched } from "./episodes";
import { useAnimeDetail, usePlayCatalog } from "@/hooks/useLocalFirst";
import { useIsMobile, useIsTouch } from "@/hooks/useMedia";

const SAVE_EVERY = 5;
type SkipKind = "op" | "ed";

/**
 * 强制横屏：播放器以左上角为原点顺时针转 90°，放在屏幕右边缘外侧，转过来正好盖满屏幕。
 * 安全区跟着转：播放器的左边对着刘海（屏幕顶部），右边对着底部横条。
 */
const ROTATED_STYLE = {
  inset: "auto",
  top: 0,
  left: "100vw",
  // 旧 Android WebView 会忽略 100dvh，导致旋转后播放区宽度为零。
  width: typeof CSS !== "undefined" && CSS.supports("width", "100dvh") ? "100dvh" : "100vh",
  height: "100vw",
  transform: "rotate(90deg)",
  transformOrigin: "top left",
  "--sa-l": "env(safe-area-inset-top)",
  "--sa-r": "env(safe-area-inset-bottom)",
  "--sa-t": "0px",
  "--sa-b": "0px",
} as CSSProperties;

const ROTATED_INSET = "max(env(safe-area-inset-top), env(safe-area-inset-bottom))";
const ROTATED_WEB_STYLE = {
  ...ROTATED_STYLE,
  left: "var(--player-short)",
  width: "var(--player-long)",
  height: "var(--player-short)",
  // 旋转后右侧对应物理屏幕底部。
  paddingRight: "var(--player-status-bar)",
  backgroundColor: "#000",
  "--sa-l": ROTATED_INSET,
  "--sa-r": ROTATED_INSET,
} as CSSProperties;

/** 当前播放位置落在哪个区间里（离终点不到 1 秒的不算，跳过后不会再次命中） */
function regionAt(skip: SkipTimes | null, t: number): SkipKind | null {
  for (const kind of ["op", "ed"] as const) {
    const r = skip?.[kind];
    if (r && t >= r[0] && t < r[1] - 1) return kind;
  }
  return null;
}

/**
 * 播放页三种布局共用一个网格，只改区域划分；播放区（st）始终是同一个元素，切换布局、进出小窗都不会重新加载视频。
 * 尺寸取自 B 站番剧播放页的实测样式（main-container / plp-layout）：
 * - 内容区宽度随视口高度变化，让 16:9 的播放器正好放进一屏：
 *   标准 calc(177.778vh − 470px + 30px + 侧栏)，宽屏 calc(177.778vh − 650px + 30px + 侧栏)；
 *   视口宽 ≥ 1680px 时分别减 505px / 735px。最小 698px + 侧栏，最大 100vw − 80px，水平居中，左右内边距 10px
 * - 侧栏 350px（≥ 1680px 时 411px），与左栏间隔 30px
 * - 标准：「播放区 . 侧栏」，番剧信息在播放区下方；宽屏：播放区通栏，下方「番剧信息 . 侧栏」，侧栏顶部留 14px
 * - 网页全屏：黑底铺满窗口，选集收进播放区里的抽屉；Esc 退出
 * 窗口窄于 1024px 时改为单列。
 */
type Breakpoint = { wide: boolean; large: boolean; mobile: boolean };
function gridFor(layout: PlayerLayout, { wide, large, mobile }: Breakpoint): CSSProperties {
  if (layout === "immersive") return { gridTemplateColumns: "minmax(0,1fr)", gridTemplateRows: "minmax(0,1fr)", gridTemplateAreas: '"st"' };
  // 手机竖屏：播放区通栏贴顶，下方区域（in）单独滚动，选项面板只盖住这块
  if (mobile) return { gridTemplateColumns: "minmax(0,1fr)", gridTemplateRows: "auto minmax(0,1fr)", gridTemplateAreas: '"st" "in"' };
  if (!wide) return { gridTemplateColumns: "minmax(0,1fr)", gridTemplateAreas: '"st" "sd" "in"', padding: "16px 16px 40px" };
  const side = large ? 411 : 350;
  const minus = layout === "theater" ? (large ? 735 : 650) : large ? 505 : 470;
  return {
    boxSizing: "content-box",
    width: `calc(177.778vh - ${minus}px + 30px + ${side}px)`,
    minWidth: `${698 + side}px`,
    maxWidth: "calc(100vw - 80px)",
    margin: "30px auto 0",
    padding: `${large ? 10 : 0}px 10px 40px`,
    gridTemplateColumns: `minmax(0,1fr) 30px ${side}px`,
    gridTemplateRows: "auto 1fr",
    gridTemplateAreas: layout === "theater" ? '"st st st" "in . sd"' : '"st . sd" "in . sd"',
    alignItems: "start",
  };
}

function useMedia(query: string): boolean {
  const [match, setMatch] = useState(() => typeof window === "undefined" || window.matchMedia(query).matches);
  useEffect(() => {
    const m = window.matchMedia(query);
    const on = () => setMatch(m.matches);
    on();
    m.addEventListener("change", on);
    return () => m.removeEventListener("change", on);
  }, [query]);
  return match;
}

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

/**
 * 播放页：浏览器 / WebView 直接播放媒体库文件，定期回报进度。
 * 编码播放不了时：桌面版自动转到 mpv 接着播；网页版可复制链接交给外部播放器
 */
export function WebPlayer({ onNavigate }: { onNavigate: (to: string) => void }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const source = useWebPlayer((s) => s.source);
  useEffect(() => {
    const onHide = () => {
      useWebPlayer.getState().open(null);
    };
    window.addEventListener("pagehide", onHide);
    return () => window.removeEventListener("pagehide", onHide);
  }, []);
  const library = source?.kind === "library" ? source.file : null;
  const session = source?.kind === "online" ? source.session : null;
  const stream = useRef<StreamActions | null>(null);
  const [tracks, setTracks] = useState<SubtitleTrack[]>([]);
  const [selected, setSelected] = useState(SUB_OFF);
  const picker = useSourcePicker((s) => s.target);
  const animeId = library?.animeId ?? session?.ref.animeId;
  const generation = useWebPlayer((s) => s.generation);
  const switchRequest = useRef(0);
  const manualSwitch = useRef<{ request: number; generation: number } | null>(null);
  const video = useRef<HTMLVideoElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const lastSaved = useRef(0);
  const [failed, setFailed] = useState(false);
  const [playing, setPlaying] = useState(false);
  const [copied, setCopied] = useState(false);
  const settings = useSettings().data;
  const catalogEnabled = !!animeId && (!!session || settings?.general.watchMode === "online");
  const catalog = usePlayCatalog(animeId ?? 0, catalogEnabled).data;
  const file = useMemo(() => library ?? (session ? catalogItem(session.ref, catalog?.episodes.find(e => e.key === session.ref.episodeKey)) : null), [library, session, catalog]);
  const network = useMobilePolicy();
  const preload = useNextEpisode(session, catalog, video,
    !network.metered && !!settings?.general.prefetchNext && settings.general.watchMode === "online" && !picker);
  const mediaKey = session?.lease.playbackId ?? library?.id;
  useEffect(() => { setSelected(SUB_OFF); }, [mediaKey]);
  useEffect(() => { if (tracks[0]) setSelected(tracks[0].id); }, [tracks[0]?.id, mediaKey]);
  const autoSkip = settings?.player.autoSkip ?? false;
  // 与桌面版一致：遵循「自动播放下一集」「从上次位置继续播放」设置
  const autoPlayNext = settings?.player.autoPlayNext ?? true;
  const resume = settings?.player.resumePlayback ?? true;
  const librarySubs = useSubtitleTracks(library, settings?.subscription.subtitleLanguage ?? "zh-Hans");
  const subs = session ? { tracks, selected, setSelected } : librarySubs;
  const subTrack = subs.tracks.find((t) => t.id === subs.selected) ?? null;
  const assState = useAssRenderer(video, library, subTrack);
  // 弹幕：在线取会话的剧集键，媒体库取集号；关掉时不请求
  const danmakuPrefs = useDanmakuPrefs();
  const danmaku = useDanmaku(animeId, danmakuEpisodeKey(session?.ref.episodeKey, library?.episode), danmakuPrefs.enabled);
  // 手机发弹幕的输入条
  const [composing, setComposing] = useState(false);
  // 发弹幕时先暂停（弹幕记在暂停的那一刻），关掉输入条后恢复原来的播放状态
  const resumeAfterCompose = useRef<HTMLVideoElement | null>(null);
  const openComposer = useCallback(() => {
    const v = video.current;
    resumeAfterCompose.current = v && !playbackPaused(v) && !v.ended ? v : null;
    pausePlayback(v);
    setComposing(true);
  }, [video]);
  // 播放器关闭（返回键可能先于输入条关掉播放器）或换了片源：收起输入条，不再续播旧视频
  useEffect(() => {
    setComposing(false);
    setLoginPrompt(false);
    resumeAfterCompose.current = null;
  }, [mediaKey]);
  const closeComposer = useCallback(() => {
    setComposing(false);
    const v = resumeAfterCompose.current;
    resumeAfterCompose.current = null;
    // 期间换了集或播放器已关闭时不再续播
    if (v && v === video.current && v.isConnected) void v.play().catch(() => {});
  }, [video]);
  // 发弹幕时未登录的提示：接着输入条的暂停（或现在暂停），关掉提示后恢复原来的播放状态
  const [loginPrompt, setLoginPrompt] = useState(false);
  const showLoginPrompt = useCallback(() => {
    const v = video.current;
    if (!composing) resumeAfterCompose.current = v && !playbackPaused(v) && !v.ended ? v : null;
    pausePlayback(v);
    setComposing(false);
    setLoginPrompt(true);
  }, [video, composing]);
  const closeLoginPrompt = useCallback(() => {
    setLoginPrompt(false);
    closeComposer();
  }, [closeComposer]);
  // 接入云服务的版本：发出的弹幕退回只存本机时要告诉用户
  const cloudAccounts = useCloudStatus().data?.available ?? false;
  const playback = usePlayback(library);
  useHlsJs(video, playback.hlsJs, () => {
    playback.hlsFailed();
    toast.info(t("player.hlsFallback"));
  });
  // 外部播放器用带签名、有时效的链接，不需要输入密码；打开时先取好，复制时不用再等网络（剪贴板要求在点击时同步写入）
  const remoteBackend = !!library && isRemoteBackend();
  const link = useQuery({ queryKey: ["media-link", library?.id], queryFn: () => ipc.mediaLink(library?.id ?? 0), enabled: !!file && remoteBackend, staleTime: 60 * 60 * 1000 }).data;
  // 片头片尾：播放器读到时长后查询；每个区间只自动跳一次，往回拖进去想看时不再跳
  const [skip, setSkip] = useState<SkipTimes | null>(null);
  const [region, setRegion] = useState<SkipKind | null>(null);
  const [notice, setNotice] = useState<SkipKind | null>(null);
  const [danmakuRow, setDanmakuRow] = useState(0);
  const autoSkipped = useRef(new Set<SkipKind>());
  // 「宽屏」记住偏好；「网页全屏」与 B 站一样只在本次有效，Esc 或再点一次退出，回到原来的布局
  const [base, setBase] = usePlayerLayout();
  const [webFull, setWebFull] = useState(false);
  const [isFull, setIsFull] = useState(false);
  const wide = useMedia("(min-width: 1024px)");
  const large = useMedia("(min-width: 1680px)");
  // 触屏（手机、平板）：手势层 + 点击打开的控制层；手机竖屏另有通栏布局，横屏手机直接铺满
  const touch = useIsTouch();
  const mobile = useIsMobile();
  const shortLandscape = useMedia("(orientation: landscape) and (max-height: 499.98px)");
  const portraitViewport = useMedia("(orientation: portrait)");
  const host = playerHost(isAndroid, isDesktopShell, navigator.userAgent);
  const {
    hasDomFullscreen, useWindowFullscreen, touchFullscreen, immersive, rotateStage, forceLandscape,
    measureWebFull, nativeFullscreen, fitAndroidPixels, blackChrome,
  } = playerPresentation({
    host, domEnabled: !!document.fullscreenEnabled, touch, mobile, wide, shortLandscape,
    portrait: portraitViewport, open: !!file, webFull, isFull,
  });
  const canFullscreen = hasDomFullscreen || useWindowFullscreen;
  const layout: PlayerLayout = immersive ? "immersive" : wide ? base : "page";
  useAndroidFullscreen(nativeFullscreen);
  const [locked, setLocked] = useState(false);
  const [brightness, setBrightness] = useBrightness();
  const markWatched = useSetWatched();
  // 小窗：播放区滚出视口后浮到右下角继续播放；关掉后回到播放区再滚出去才会重新出现
  const scroller = useRef<HTMLDivElement>(null);
  const rotatedPhone = forceLandscape && mobile && !isAndroid;
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!measureWebFull || !el) return;
    const measure = () => {
      const { innerWidth, innerHeight } = window;
      const appleStandalone = host === "browser" && (
        (navigator as Navigator & { standalone?: boolean }).standalone === true ||
        (CSS.supports("-webkit-touch-callout", "none") && window.matchMedia("(display-mode: standalone)").matches)
      );
      const statusBar = standaloneStatusBar(appleStandalone, window.screen, innerWidth, innerHeight);
      el.style.setProperty("--player-short", `${innerWidth}px`);
      el.style.setProperty("--player-long", `${innerHeight}px`);
      el.style.setProperty("--player-status-bar", `${statusBar}px`);
    };
    measure();
    window.addEventListener("resize", measure);
    window.addEventListener("orientationchange", measure);
    return () => {
      window.removeEventListener("resize", measure);
      window.removeEventListener("orientationchange", measure);
      el.style.removeProperty("--player-short");
      el.style.removeProperty("--player-long");
      el.style.removeProperty("--player-status-bar");
    };
  }, [measureWebFull, host]);
  // Android Chrome 会把全屏尺寸先向上取整为 CSS 像素，再向上取整为设备像素。
  // 例如 2240×1080 @2.75 变为 2242×1081。用屏幕尺寸估算偶数像素边界，
  // 只收紧与屏幕相符的全屏播放区，不改变分屏、缩放和原生 Android 的布局。
  useLayoutEffect(() => {
    const el = stage.current;
    if (!fitAndroidPixels || !el) return;
    const fit = () => {
      const dpr = window.devicePixelRatio;
      const viewport = window.visualViewport;
      const width = androidPixelLimit(screen.width, viewport?.width ?? innerWidth, dpr, viewport?.scale);
      const height = androidPixelLimit(screen.height, viewport?.height ?? innerHeight, dpr, viewport?.scale);
      el.style.maxWidth = rotateStage ? height : width;
      el.style.maxHeight = rotateStage ? width : height;
      if (rotateStage) el.style.left = width || "100vw";
    };
    fit();
    window.addEventListener("resize", fit);
    return () => {
      window.removeEventListener("resize", fit);
      el.style.maxWidth = el.style.maxHeight = "";
      if (rotateStage) el.style.left = "";
    };
  }, [fitAndroidPixels, rotateStage]);
  const slot = useRef<HTMLDivElement>(null);
  const [outOfView, setOutOfView] = useState(false);
  const [miniOff, setMiniOff] = useState(false);
  // 手机上播放区吸顶，不需要小窗
  const mini = !mobile && layout !== "immersive" && outOfView && !miniOff;
  // 黑底播放（网页全屏 / 横屏铺满 / 手机竖屏）时，状态栏和页面底色跟着变黑：
  // iPad 等设备的状态栏区域取 theme-color 与页面底色，浅色主题下会在视频上方露出一条白边
  useLayoutEffect(() => {
    if (!blackChrome) return;
    const html = document.documentElement;
    const status = document.querySelector<HTMLMetaElement>('meta[name="apple-mobile-web-app-status-bar-style"]');
    const previous = status?.content;
    html.setAttribute("data-player-black", "");
    if (status) status.content = "black";
    syncBrowserChrome();
    return () => {
      html.removeAttribute("data-player-black");
      if (status && previous !== undefined) status.content = previous;
      syncBrowserChrome();
    };
  }, [blackChrome]);
  const files = useQuery({
    queryKey: queryKeys.libraryFiles(file?.animeId ?? null, file?.title ?? ""),
    queryFn: () => ipc.listLibraryFiles(file?.animeId ?? null, file?.title ?? ""),
    enabled: !!file && !isAndroid,
  }).data;
  const detail = useAnimeDetail(file?.animeId ?? 0, { enabled: !!file?.animeId, staleTime: 60 * 60 * 1000 }).query.data;
  const slots = useMemo(() => {
    const librarySlots = episodeSlots(files ?? (library ? [library] : []), detail);
    if (!catalogEnabled || !catalog || !animeId) return librarySlots;
    const used = new Set<number>();
    const episodes = catalog.episodes.filter(e => e.aired || e.key === session?.ref.episodeKey).map(e => {
      const local = files?.find(f => f.id === e.localMediaId && !f.missing);
      if (local) used.add(local.id);
      const ref = { animeId, episodeKey: e.key, animeTitle: file?.title ?? "", episodeTitle: e.title };
      const item = session?.ref.episodeKey === e.key || !local ? catalogItem(ref, e) : local;
      return { key: e.key, ep: e.number, label: e.kind === "sp" ? "SP" + e.number : String(e.number), name: e.title, file: item };
    });
    return [...episodes, ...librarySlots.filter(s => s.file && typeof s.file.id === "number" && !used.has(s.file.id))];
  }, [files, library, detail, catalogEnabled, catalog, animeId, session, file?.title]);

  useEffect(() => {
    setFailed(false);
    setCopied(false);
    setSkip(null);
    setRegion(null);
    setNotice(null);
    autoSkipped.current.clear();
    lastSaved.current = 0;
  }, [mediaKey]);

  useEffect(() => {
    const el = slot.current;
    if (!el || layout === "immersive") {
      setOutOfView(false);
      return;
    }
    const io = new IntersectionObserver(
      ([entry]) => {
        // 被顶栏挡住的部分不算可见；露出不到四分之一就当作滚出去了
        const out = !entry || entry.intersectionRatio < 0.25;
        setOutOfView(out);
        if (!out) setMiniOff(false);
      },
      { root: scroller.current, rootMargin: "-64px 0px 0px 0px", threshold: [0, 0.25, 0.5] },
    );
    io.observe(el);
    return () => io.disconnect();
  }, [layout, file]);

  const fullscreen = () => {
    if (touch && webFull && !document.fullscreenElement) {
      leaveWebFull();
      return;
    }
    if (hasDomFullscreen) {
      // 全屏元素本身的 transform 受浏览器限制，触屏改为让外层占位进入全屏。
      const orientation = screen.orientation as (ScreenOrientation & { lock?: (o: string) => Promise<void> }) | undefined;
      if (document.fullscreenElement) {
        void document.exitFullscreen().catch(() => {});
      } else {
        const target = touch ? slot.current : stage.current;
        if (!target) return;
        void target.requestFullscreen()
          .then(() => {
            if (touch && document.fullscreenElement === target) void orientation?.lock?.("landscape").catch(() => {});
          })
          .catch(() => {
            // 浏览器声明支持全屏仍可能拒绝请求，旧会话的失败不能影响新播放。
            if (target.isConnected && !document.fullscreenElement && useWebPlayer.getState().generation === generation) enterWebFull();
          });
      }
      return;
    }
    if (!useWindowFullscreen) {
      if (touch) enterWebFull();
      return;
    }
    void import("@tauri-apps/api/window")
      .then(async ({ getCurrentWindow }) => {
        const win = getCurrentWindow();
        const next = !(await win.isFullscreen());
        await win.setFullscreen(next);
        setIsFull(next);
      })
      .catch(() => {});
  };

  useEffect(() => {
    if (!webFull && !(useWindowFullscreen && isFull)) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // 窗口原生全屏时 Esc 先退出真全屏；浏览器全屏时 Esc 先由浏览器退出全屏
      if (useWindowFullscreen && isFull) {
        void import("@tauri-apps/api/window")
          .then(({ getCurrentWindow }) => getCurrentWindow().setFullscreen(false))
          .then(() => setIsFull(false))
          .catch(() => {});
        return;
      }
      if (document.fullscreenElement || useSourcePicker.getState().target) return;
      if (panelPushed.current) setPanel(null);
      else leaveWebFull();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [webFull, useWindowFullscreen, isFull]);

  // 关闭播放页时退出窗口原生全屏，避免把主界面留在全屏状态
  useEffect(() => {
    if (file || !useWindowFullscreen || !isFull) return;
    void import("@tauri-apps/api/window")
      .then(({ getCurrentWindow }) => getCurrentWindow().setFullscreen(false))
      .then(() => setIsFull(false))
      .catch(() => {});
  }, [file, useWindowFullscreen, isFull]);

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

  // 浏览器全屏或 macOS 窗口原生全屏状态同步
  useEffect(() => {
    if (hasDomFullscreen) {
      const on = () => {
        const el = document.fullscreenElement;
        setIsFull(!!el && (el === stage.current || el === slot.current));
      };
      document.addEventListener("fullscreenchange", on);
      return () => document.removeEventListener("fullscreenchange", on);
    }
    if (!useWindowFullscreen || !file) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/window")
      .then(async ({ getCurrentWindow }) => {
        const win = getCurrentWindow();
        const sync = () => {
          void win.isFullscreen().then((v) => active && setIsFull(v)).catch(() => {});
        };
        sync();
        const off = await win.onResized(sync);
        if (active) unlisten = off;
        else off();
      })
      .catch(() => {});
    return () => {
      active = false;
      unlisten?.();
    };
  }, [hasDomFullscreen, useWindowFullscreen, file]);

  // 系统返回键也能退出浏览器全屏。
  useEffect(() => {
    if (!touchFullscreen) return;
    return () => {
      try { screen.orientation?.unlock?.(); } catch { /* 有些浏览器限制方向控制 */ }
    };
  }, [touchFullscreen]);

  const pcControlsVisible = useControlsVisible(stage, video, mediaKey);
  const touchControls = useTouchControls(video, mediaKey);
  const controlsVisible = touch ? touchControls.visible && !locked : pcControlsVisible;
  // 换集、关闭时解除锁屏
  useEffect(() => setLocked(false), [file?.id]);
  // 解锁按钮只在横屏 / 全屏显示：转回竖屏或退出全屏时自动解锁，避免控制层再也打不开
  const expanded = layout === "immersive" || isFull;
  useEffect(() => {
    if (!expanded) setLocked(false);
  }, [expanded]);

  // 触屏：打开播放页时压一条历史记录，系统返回键 / 返回手势先关闭播放页而不是离开当前页面
  const historyPushed = useRef(false);
  const closeRef = useRef<() => void>(() => {});
  const open_ = !!file;
  // 触屏选项面板（字幕、倍速、选集、更多）：打开时也压一条记录，返回键先关面板
  const [panel, setPanelState] = useState<TouchPanel | null>(null);
  const panelPushed = useRef(false);
  /** 触屏沉浸全屏（iPhone 强制横屏）也压一条记录：返回先退出全屏，和 App 播放器一致 */
  const fullPushed = useRef(false);
  /** 发弹幕的登录提示（触屏）也压一条记录：返回键先关提示 */
  const loginPushed = useRef(false);
  const closeLoginRef = useRef(closeLoginPrompt);
  closeLoginRef.current = closeLoginPrompt;
  /** 自己调 history.back / go 撤记录时，忽略随之而来的那次 popstate */
  const ignorePop = useRef(false);
  /** 后退 n 条自己压入的记录。播放页可能随即卸载、onPop 不在了，所以另挂一个一次性监听复位标志 */
  const goBack = (n: number, then?: () => void) => {
    ignorePop.current = true;
    pickerHistory.playerUnwinding = true;
    const fallback = setTimeout(() => { pickerHistory.playerUnwinding = false; }, 1000);
    window.addEventListener(
      "popstate",
      () => {
        ignorePop.current = false;
        pickerHistory.playerUnwinding = false;
        clearTimeout(fallback);
        then?.();
      },
      { once: true },
    );
    window.history.go(-n);
  };
  const enterWebFull = () => {
    if (touch && !fullPushed.current) {
      window.history.pushState({ aninestPlayerFull: true }, "");
      fullPushed.current = true;
    }
    setWebFull(true);
  };
  const leaveWebFull = () => {
    if (fullPushed.current) {
      fullPushed.current = false;
      goBack(1);
    }
    setWebFull(false);
  };
  const setPanel = (next: TouchPanel | null) => {
    if (next && touch && !panelPushed.current) {
      window.history.pushState({ aninestPlayerPanel: true }, "");
      panelPushed.current = true;
    } else if (!next && panelPushed.current) {
      panelPushed.current = false;
      goBack(1);
    }
    setPanelState(next);
  };
  // 登录提示打开时压记录；用按钮、Esc 或换集关掉时撤掉。返回键关掉的（onPop）和关闭播放页撤过的不再撤
  useEffect(() => {
    if (loginPrompt && open_ && touch && !loginPushed.current) {
      window.history.pushState({ aninestPlayerLogin: true }, "");
      loginPushed.current = true;
    } else if (!loginPrompt && loginPushed.current) {
      loginPushed.current = false;
      goBack(1);
    }
  }, [loginPrompt, open_, touch]);
  // 竖屏面板渲染进视频下方区域
  const [lower, setLower] = useState<HTMLDivElement | null>(null);
  useEffect(() => {
    if (!open_) {
      setWebFull(false);
      setPanelState(null);
      panelPushed.current = false;
      fullPushed.current = false;
      loginPushed.current = false;
    }
  }, [open_]);
  useEffect(() => {
    if (!open_) return;
    // 从详情页选源进来时，选源面板已经在窗口画出来之前压好了记录，直接接管
    // 只接管确实还在的那条记录：选源后、播放页挂上前若已右滑撤掉，就自己重新压
    const adopted = pickerHistory.pushed && (window.history.state as { aninestPicker?: boolean } | null)?.aninestPicker === true;
    pickerHistory.pushed = false;
    if (!touch) {
      // 触屏判定在选源后变了（如 iPad 接上了触控板）：这里不管返回，把那条记录撤掉
      if (adopted) goBack(1);
      return;
    }
    if (!adopted) window.history.pushState({ aninestPlayer: true }, "");
    historyPushed.current = true;
    const onPop = () => {
      if (ignorePop.current) {
        ignorePop.current = false;
        return;
      }
      if (loginPushed.current) {
        loginPushed.current = false;
        closeLoginRef.current();
        return;
      }
      if (useSourcePicker.getState().target) {
        useSourcePicker.setState({ target: null });
        window.history.pushState({ aninestPlayer: true }, "");
        return;
      }
      if (panelPushed.current) {
        panelPushed.current = false;
        setPanelState(null);
        return;
      }
      if (fullPushed.current) {
        fullPushed.current = false;
        setWebFull(false);
        return;
      }
      // 关闭按钮已撤掉记录并关闭过播放页，这次返回不再重复关闭
      if (!historyPushed.current) return;
      historyPushed.current = false;
      closeRef.current();
    };
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, [open_, touch]);

  // 与 B 站一致的快捷键：空格 播放/暂停，←/→ 快退/快进 5 秒，↑/↓ 音量，F 全屏
  useEffect(() => {
    if (!file || picker) return;
    const onKey = (e: KeyboardEvent) => {
      const v = video.current;
      // 在输入框、下拉框里打字时不拦截
      const typing = e.target instanceof Element && !!e.target.closest("input, textarea, select, [contenteditable], [role=listbox], [role=menu]");
      if (!v || e.altKey || e.ctrlKey || e.metaKey || typing) return;
      if (e.key === " " || e.key === "k") {
        e.preventDefault();
        togglePlayback(v);
      } else if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
        e.preventDefault();
        v.currentTime = Math.max(0, Math.min(Number.isFinite(v.duration) ? v.duration : Infinity, v.currentTime + (e.key === "ArrowRight" ? 5 : -5)));
      } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
        e.preventDefault();
        v.muted = false;
        v.volume = Math.max(0, Math.min(1, Math.round((v.volume + (e.key === "ArrowUp" ? 0.1 : -0.1)) * 10) / 10));
      } else if (e.key === "f" || e.key === "F") {
        e.preventDefault();
        fullscreen();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  // 桌面版：窗口隐藏到托盘时暂停（不然在后台继续出声），切到后台时先存一次进度
  useEffect(() => {
    if (!isDesktopShell || !file) return;
    const onHide = () => {
      if (document.visibilityState !== "hidden") return;
      void save(false).catch(() => {});
      void import("@tauri-apps/api/window")
        .then(({ getCurrentWindow }) => getCurrentWindow().isVisible())
        .then((visible) => !visible && pausePlayback(video.current))
        .catch(() => {});
    };
    document.addEventListener("visibilitychange", onHide);
    return () => document.removeEventListener("visibilitychange", onHide);
  });

  useEffect(() => {
    if (!source) return;
    let pausedVideo: HTMLVideoElement | null = null;
    let resumeAfterCancel = false;
    return useSourcePicker.subscribe(({ target }, previous) => {
      if (!previous.target && target) {
        pausedVideo = video.current;
        resumeAfterCancel = !!pausedVideo && !playbackPaused(pausedVideo);
        pausePlayback(pausedVideo);
      } else if (!target && pausedVideo) {
        if (resumeAfterCancel && useWebPlayer.getState().source === source) void pausedVideo.play().catch(() => {});
        pausedVideo = null;
      }
    });
  }, [source]);

  useEffect(() => {
    if (!isAndroid || !source) return;
    const leave = () => { if (document.hidden) closeRef.current(); };
    const networkChange = (e: Event) => { if (!(e as CustomEvent).detail.active) closeRef.current(); };
    document.addEventListener("visibilitychange", leave);
    window.addEventListener("ani-network", networkChange);
    return () => {
      document.removeEventListener("visibilitychange", leave);
      window.removeEventListener("ani-network", networkChange);
    };
  }, [source]);

  if (!file) return null;

  const save = (finished: boolean): Promise<void> => {
    if (!finished && video.current?.ended) return Promise.resolve();
    if (session) return stream.current?.save(finished) ?? Promise.resolve();
    const v = video.current;
    if (!library || !v || !Number.isFinite(v.currentTime) || (v.currentTime < 1 && !finished)) return Promise.resolve();
    lastSaved.current = v.currentTime;
    return ipc.savePlayback(library.id, finished ? 0 : v.currentTime, Number.isFinite(v.duration) ? v.duration : null, finished);
  };
  /** 桌面版：关掉播放页，用 mpv 播放 target（调用前已保存好进度）；unsupported 表示是播放页解码不了才转过去 */
  const toMpv = (target: MediaFile, unsupported: boolean) => {
    useWebPlayer.getState().open(null);
    ipc.playMedia(target.id).then(
      () => {
        if (unsupported) toast.info(t("player.mpvHandoff"));
        void qc.invalidateQueries({ queryKey: ["player"] });
        void qc.invalidateQueries({ queryKey: ["library-files"] });
      },
      (e: AppError) => toast.error(t("player.failed"), e.message),
    );
  };
  /** 换集：要用 mpv 的文件（如开了超分插帧、macOS 上的 AVI）直接交给 mpv，其余留在播放页 */
  const open = (target: MediaFile) => {
    if (needsMpv(target, settings?.player)) return toMpv(target, false);
    useWebPlayer.getState().open({ kind: "library", file: target });
    void qc.invalidateQueries({ queryKey: ["library-files"] });
  };
  const active = () => useWebPlayer.getState().generation === generation;
  const currentSwitch = (request: number) => active() && switchRequest.current === request;

  const selectOnline = async (ref: EpisodeRef, request: number) => {
    const valid = beginSelection();
    const active = () => valid() && currentSwitch(request);
    const prepared = await preload.take(ref, active);
    if (!active()) return;
    if (prepared) useWebPlayer.getState().open({ kind: "online", session: prepared });
    else selectEpisodeSource(ref);
  };

  /** 换到同一部番的上一集 / 下一集；等待期间可离开播放器或发起另一次选集。 */
  const go = async (forward: boolean, request: number): Promise<boolean> => {
    if (!currentSwitch(request)) return false;
    if (catalogEnabled && catalog && animeId) {
      const key = session?.ref.episodeKey ?? catalog.episodes.find(e => e.localMediaId === library?.id)?.key
        ?? (library?.episode != null ? `ep:${library.episode}` : null);
      const current = catalog.episodes.find(e => e.key === key);
      if (current) {
        const items = catalog.episodes.filter(e => e.kind === current.kind && (e.aired || e.key === key));
        const next = items[items.indexOf(current) + (forward ? 1 : -1)];
        if (!next) return false;
        await selectOnline({ animeId, episodeKey: next.key, animeTitle: file.title, episodeTitle: next.title }, request);
        return true;
      }
    }
    if (!library) return false;
    const target = await ipc.adjacentMedia(library.id, forward).catch(() => null);
    if (!target || !currentSwitch(request)) return false;
    open(target);
    return true;
  };
  const hasManualSwitch = () => manualSwitch.current?.generation === generation;
  const selectManually = (select: (request: number) => void | Promise<boolean>) => {
    beginSelection();
    const request = ++switchRequest.current;
    manualSwitch.current = { request, generation };
    void save(false)
      .catch(() => {})
      .then(async () => { await select(request); })
      .catch(() => {})
      .finally(() => {
        if (manualSwitch.current?.request === request) manualSwitch.current = null;
      });
  };
  const switchTo = (forward: boolean) => selectManually((request) => go(forward, request));
  /** 从选集面板换集：先保存当前进度 */
  const playFile = (target: PlayerItem) => selectManually(async (request) => {
    if (!currentSwitch(request)) return false;
    if ("episodeRef" in target) await selectOnline(target.episodeRef, request);
    else {
      const canonical = catalogEnabled && catalog?.episodes.find(e => e.localMediaId === target.id);
      if (canonical && animeId) selectEpisodeSource({ animeId, episodeKey: canonical.key, animeTitle: file.title, episodeTitle: canonical.title });
      else open(target);
    }
    return true;
  });
  const ended = () => {
    const request = autoPlayNext && !hasManualSwitch() ? ++switchRequest.current : null;
    void save(true)
      .catch(() => {})
      .then(async () => {
        if (session) void qc.invalidateQueries({ queryKey: queryKeys.playCatalog(session.ref.animeId) });
        if (request !== null && (await go(true, request))) return;
        void qc.invalidateQueries({ queryKey: ["library"] });
        void qc.invalidateQueries({ queryKey: ["library-files"] });
      });
  };
  const chooseSubtitle = (id: string) => {
    subs.setSelected(id);
    if (library) rememberSubtitle(library, subs.tracks.find((t) => t.id === id) ?? null);
  };
  /** 撤掉播放页与面板压入的历史记录；then：撤完之后再做的事（如跳到番剧详情） */
  const unwindHistory = (then?: () => void) => {
    const n = (historyPushed.current ? 1 : 0) + (panelPushed.current ? 1 : 0) + (fullPushed.current ? 1 : 0) + (loginPushed.current ? 1 : 0);
    historyPushed.current = false;
    panelPushed.current = false;
    fullPushed.current = false;
    loginPushed.current = false;
    if (!n) return then?.();
    goBack(n, then);
  };
  /** 触屏关闭按钮：退出全屏，并撤掉打开时压入的历史记录 */
  const closeFromUi = () => {
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
    unwindHistory();
    close();
  };
  /** 关闭播放页并打开番剧详情 */
  const leaveTo = (to: string) => {
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
    close();
    unwindHistory(() => onNavigate(to));
  };
  const togglePip = () => {
    const v = video.current as (HTMLVideoElement & { webkitSetPresentationMode?: (m: string) => void; webkitPresentationMode?: string }) | null;
    if (!v) return;
    if (document.pictureInPictureElement) void document.exitPictureInPicture().catch(() => {});
    else if (document.pictureInPictureEnabled && v.requestPictureInPicture) void v.requestPictureInPicture().catch(() => {});
    else v.webkitSetPresentationMode?.(v.webkitPresentationMode === "picture-in-picture" ? "inline" : "picture-in-picture");
  };
  const canPip = !isAndroid &&
    typeof document !== "undefined" &&
    (document.pictureInPictureEnabled || typeof (HTMLVideoElement.prototype as { webkitSetPresentationMode?: unknown }).webkitSetPresentationMode === "function");
  const close = () => {
    // 等最后一次进度保存完再刷新：媒体库排序与「继续」的集数都取决于它
    const saved = save(false).catch(() => {});
    useWebPlayer.getState().open(null);
    void saved.then(() => {
      if (session) void qc.invalidateQueries({ queryKey: queryKeys.playCatalog(session.ref.animeId) });
      void qc.invalidateQueries({ queryKey: ["library"] });
      void qc.invalidateQueries({ queryKey: ["library-files"] });
    });
  };
  closeRef.current = isAndroid ? closeFromUi : close;
  /** 桌面版：播放页解码不了时保存进度，用 mpv 从同一位置接着播；找不到 mpv 时显示失败提示 */
  const fallbackToMpv = async () => {
    if (hasManualSwitch()) return;
    const request = switchRequest.current;
    const state = await qc.fetchQuery({ queryKey: ["player"], queryFn: ipc.getPlayerState, staleTime: 5_000 }).catch(() => null);
    if (!currentSwitch(request)) return;
    if (!state?.available) return setFailed(true);
    await save(false).catch(() => {});
    if (currentSwitch(request) && library) toMpv(library, true);
  };
  const skipTo = (kind: SkipKind) => {
    const v = video.current;
    const r = skip?.[kind];
    if (v && r) v.currentTime = Math.min(r[1], Number.isFinite(v.duration) ? v.duration : r[1]);
    setRegion(null);
  };
  const copy = () => {
    const url = link ? `${externalMediaOrigin()}${link}` : mediaUrl(library!.id);
    // 局域网 http 访问不是安全上下文，没有 navigator.clipboard：退回到选中文本再复制
    if (navigator.clipboard) {
      void navigator.clipboard.writeText(url).then(() => setCopied(true), () => setCopied(copyByCommand(url)));
    } else {
      setCopied(copyByCommand(url));
    }
  };

  /** 发弹幕：以当前播放时间记下，成功后立即出现在弹幕层；弹幕关着时顺手打开 */
  const sendDanmaku = async (text: string, mode: DanmakuMode, color: number) => {
    const v = video.current;
    if (!v) return false;
    try {
      const saved = await danmaku.send({ time: v.currentTime, mode, color, text });
      if (!danmakuPrefs.enabled) danmakuPrefs.set({ enabled: true });
      // 已登录却只存了本机：云服务暂不可用，退回了本机保存（没接入云服务的本就只存本机，不提示）
      if (saved?.source === "local" && cloudAccounts) toast.info(t("player.danmaku.cloudFallback"));
      return true;
    } catch (e) {
      // 接入云服务的版本要登录才能发：收起输入条，提示去设置页登录
      if ((e as AppError).field === "cloudAccount") {
        showLoginPrompt();
        void qc.invalidateQueries({ queryKey: queryKeys.cloudStatus });
        return false;
      }
      toast.error(t("player.danmaku.sendFailed"), (e as AppError).message);
      return false;
    }
  };
  const toggleWatched = () => {
    const watched = !(current?.file ?? file).finished;
    if (session) {
      void ipc.setEpisodeWatched(session.ref.animeId, [session.ref.episodeKey], watched)
        .then(() => qc.invalidateQueries({ queryKey: queryKeys.playCatalog(session.ref.animeId) }))
        .catch((e: AppError) => toast.error(t("common.errorTitle"), e.message));
    } else if (library) markWatched.mutate({ ids: [library.id], watched });
  };
  const changeSource = () => {
    if (!session) return;
    const v = video.current;
    const target = { ...session.ref };
    // 起播前的 0 秒和默认暂停不代表用户选择，保留原断点和播放意图。
    if (v && v.readyState >= HTMLMediaElement.HAVE_METADATA) {
      target.resumeAt = v.currentTime;
      if (!playbackPaused(v) || v.played.length > 0) target.startPaused = playbackPaused(v);
    }
    useSourcePicker.setState({ target });
  };
  const portrait = mobile && !immersive;
  const big = immersive || isFull;
  const touchCompose = danmaku.ready && !portrait && !big;
  // 「跳过片头」浮在工具栏上方：弹幕输入框单独占一行时跟着抬高，不压进度条
  const skipBottom = touch
    ? controlsVisible ? (big ? 104 : 56 + (touchCompose ? COMPOSE_ROW : 0)) : 16
    : controlsVisible ? (big ? 112 : 74) + danmakuRow : 24;
  const subtitleOptions = subs.tracks.length
    ? [{ value: SUB_OFF, label: t("player.subtitlesOff") }, ...subs.tracks.map((s) => ({ value: s.id, label: s.embedded ? t("player.subtitleEmbedded", { label: s.label }) : s.label }))]
    : [];
  const current = slots.find((s) => s.file?.id === file.id);

  return (
    <div
      role="dialog"
      aria-label={file.title}
      data-layout={layout}
      data-rotated={forceLandscape || undefined}
      ref={scroller}
      style={forceLandscape
        ? (measureWebFull ? ROTATED_WEB_STYLE : ROTATED_STYLE)
        : measureWebFull ? { paddingBottom: "var(--player-status-bar)" } : undefined}
      className={cn(
        "fixed inset-0 z-50",
        immersive ? "dark flex flex-col overflow-hidden bg-black" : portrait ? "flex flex-col overflow-hidden bg-bg pt-[env(safe-area-inset-top)]" : "overflow-y-auto bg-bg",
      )}
    >
        {/* 手机竖屏：状态栏区域盖一条黑底，吸顶的播放区上方不露出滚动内容 */}
        {portrait && <div aria-hidden className="fixed inset-x-0 top-0 z-20 h-[env(safe-area-inset-top)] bg-black" />}
        {/* 顶栏照 B 站：字标、主导航、搜索。网页全屏时与 B 站一样不显示，播放器铺满窗口；手机上改由播放区左上角的关闭按钮离开 */}
        {!immersive && !mobile && (
          <PlayerHeader
            onNavigate={(to) => {
              close();
              onNavigate(to);
            }}
          />
        )}

      <div className={cn("grid", (immersive || portrait) && "min-h-0 w-full flex-1")} style={gridFor(layout, { wide, large, mobile: portrait })}>

        {/* 播放区占位：决定网格里的尺寸；真正的播放区在里面，小窗时脱离占位浮到右下角（同一个元素，不打断播放） */}
        <div
          ref={slot} data-video-slot=""
          style={{ gridArea: "st" }}
          className={cn(
            "relative min-h-0 bg-black",
            !immersive && "aspect-video overflow-hidden rounded-xl shadow-card",
            portrait && "z-10 rounded-none shadow-none",
          )}
        >
        {mini && <p className="absolute inset-0 flex items-center justify-center text-[13px] text-white/50">{t("player.miniPlaying")}</p>}
        <div
          data-player-stage
          data-rotated={rotateStage || undefined}
          style={rotateStage ? ROTATED_STYLE : undefined}
          ref={stage}
          className={cn(mini ? cn("fixed right-[99px] bottom-12 z-30 overflow-hidden rounded bg-black shadow-pop", large ? "h-[225px] w-[400px]" : "h-[180px] w-[320px]") : "absolute inset-0", "isolate")}
        >
          {/* 舞台 isolate、视频 z-index 为 -1，画面始终在最底层；之后插入的 ASS 字幕层与控制栏按文档顺序盖在弹幕上 */}
          {danmakuPrefs.enabled && !failed && !mini && danmaku.comments.length > 0 && (
            <DanmakuLayer video={video} mediaKey={mediaKey} comments={danmaku.comments} prefs={danmakuPrefs} />
          )}
          {session ? <OnlineMedia controlsVisible={controlsVisible} key={mediaKey} session={session} video={video} actions={stream} fullscreen={fullscreen}
            style={touch && brightness !== 1 ? { filter: `brightness(${brightness})` } : undefined}
            subtitle={selected} onTracks={setTracks} onPlaying={setPlaying} onEnd={ended} changeSource={changeSource} /> : library && <PlaybackVideo
            ref={video}
            key={file.id}
            src={playback.src}
            style={touch && brightness !== 1 ? { filter: `brightness(${brightness})` } : undefined}
            onDoubleClick={fullscreen}
            onLoadedMetadata={(e) => {
              // 看完后重看中途关闭也会留下进度：与桌面版一致，有进度就从那里继续
              const start = file.position ?? 0;
              if (resume && start > 5) e.currentTarget.currentTime = start;
              const id = library.id;
              const duration = e.currentTarget.duration;
              if (Number.isFinite(duration)) {
                ipc
                  .getSkipTimes(id, duration)
                  .then((s) => active() && setSkip(s))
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
            onPlay={() => setPlaying(true)}
            onPause={() => {
              setPlaying(false);
              void save(false);
            }}
            onEnded={ended}
            onError={(e) => {
              // 3：解码失败，4：编码或封装不支持（如没装 HEVC 扩展的 Windows、转封装不支持的 MKV）
              // hls.js 播放时解码错误由它自己恢复，恢复不了会退回读原文件（见 useHlsJs）
              if (playback.hlsJs) return;
              const code = e.currentTarget.error?.code;
              if (isDesktopLocal() && (code === 3 || code === 4)) void fallbackToMpv();
              else setFailed(true);
            }}
          >
            {subTrack?.format === "vtt" && <track key={subTrack.id} kind="subtitles" src={subtitleUrl(library.id, subTrack.id)} srcLang={subTrack.lang ?? undefined} label={subTrack.label} default />}
          </PlaybackVideo>}
          {touch && !failed && !mini && (
            <GestureLayer
              video={video}
              locked={locked}
              brightness={brightness}
              onBrightness={setBrightness}
              onTap={touchControls.toggle}
              onActivity={touchControls.show}
            />
          )}
          {assState !== "idle" && !failed && (
            <div role="status" className="pointer-events-none absolute bottom-20 left-1/2 -translate-x-1/2 rounded-md bg-black/70 px-3 py-1.5 text-[13px] text-white">
              {t(assState === "loading" ? "player.subtitleLoading" : "player.subtitleFailed")}
            </div>
          )}
          {region && !failed && (
            <Button variant="secondary" size={mini ? "sm" : undefined} className={cn(
                "absolute bg-black/70 text-white hover:bg-black/85",
                mini
                  ? "right-2 bottom-12"
                  : touch
                    ? "right-[max(1rem,var(--sa-r,env(safe-area-inset-right)))] h-11 rounded-full px-4"
                    : "right-6",
                "z-10 transition-[bottom] duration-200",
              )} style={mini ? undefined : { bottom: skipBottom }} onClick={() => skipTo(region)}>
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
            <div role="alert" className="absolute inset-x-0 top-1/2 mx-auto w-[min(28rem,90vw)] -translate-y-1/2 rounded-xl bg-surface-2 p-5 text-center text-[13px] text-fg">
              <p>{t(remoteBackend ? "player.webUnsupported" : "player.desktopUnsupported")}</p>
              {remoteBackend && (
                <Button className="mt-3" variant="primary" size="sm" onClick={copy}>
                  <Link2 />
                  {copied ? t("player.linkCopied") : t("player.copyLink")}
                </Button>
              )}
            </div>
          )}
          {touch ? (
            <TouchControls
              panel={panel}
              onPanel={setPanel}
              portal={portrait ? lower : null}
              video={video}
              mediaKey={mediaKey}
              visible={controlsVisible && !failed}
              title={[file.episode != null ? t("anime.episodeN", { n: file.episode }) : null, current?.name || file.title].filter(Boolean).join(" ")}
              rotatedPhone={rotatedPhone}
              expanded={immersive || isFull}
              locked={locked}
              onLock={setLocked}
              onActivity={touchControls.show}
              onClose={closeFromUi}
              onPrev={file.episode != null ? () => switchTo(false) : undefined}
              nextStatus={preload.status}
              onNext={file.episode != null ? () => switchTo(true) : undefined}
              subtitles={subtitleOptions}
              subtitle={subs.selected}
              onSubtitle={chooseSubtitle}
              fullscreen={isFull || webFull}
              onFullscreen={fullscreen}
              episodes={slots}
              currentId={file.id}
              onPlayEpisode={playFile}
              onChangeSource={session ? changeSource : undefined}
              marks={[skip?.op, skip?.ed].filter((r): r is [number, number] => !!r)}
              onCopyLink={remoteBackend ? copy : null}
              linkCopied={copied}
              onPip={canPip ? togglePip : null}
              watched={!!(current?.file ?? file).finished}
              onToggleWatched={toggleWatched}
              danmaku={!!animeId}
              // 平板小窗放不下输入框
              onComposeDanmaku={danmaku.ready && !mini ? openComposer : undefined}
            />
          ) : (
          <PlayerControls
            video={video}
            mediaKey={mediaKey}
            visible={controlsVisible && !failed}
            title={[file.episode != null ? t("anime.episodeN", { n: file.episode }) : null, current?.name || file.title].filter(Boolean).join(" ")}
            compact={mini}
            onPrev={file.episode != null ? () => switchTo(false) : undefined}
            nextStatus={preload.status}
            onNext={file.episode != null ? () => switchTo(true) : undefined}
            subtitles={subtitleOptions}
            subtitle={subs.selected}
            onSubtitle={chooseSubtitle}
            theater={wide ? layout === "theater" : null}
            onTheater={() => setBase(layout === "theater" ? "page" : "theater")}
            webFull={webFull}
            onWebFull={() => setWebFull(!webFull)}
            fullscreen={isFull}
            onFullscreen={canFullscreen ? fullscreen : null}
            episodes={slots}
            currentId={file.id}
            onPlayEpisode={playFile}
              onChangeSource={session ? changeSource : undefined}
            marks={[skip?.op, skip?.ed].filter((r): r is [number, number] => !!r)}
            danmaku={!!animeId}
            onSendDanmaku={danmaku.ready && !portrait ? sendDanmaku : undefined}
            onDanmakuRow={setDanmakuRow}
          />
          )}
          {mini && (
            <button aria-label={t("player.closeMini")} title={t("player.closeMini")} className="absolute top-1.5 right-1.5 z-10 flex size-7 items-center justify-center rounded-full bg-black/60 text-white hover:bg-black/80" onClick={() => setMiniOff(true)}>
              <X className="size-4" />
            </button>
          )}
        </div>
        </div>

        {portrait && (
          // 手机竖屏：视频下方区域单独滚动；字幕、倍速、选集等面板渲染进这里，只盖住这块
          <div ref={setLower} data-video-info="" style={{ gridArea: "in" }} className="relative min-h-0">
            <div className="absolute inset-0 overflow-y-auto overscroll-contain">
              <MobilePlayerInfo
                video={video}
                file={file}
                current={current}
                slots={slots}
                detail={detail}
                onPanel={setPanel}
                onPlay={playFile}
                hasSubtitles={subtitleOptions.length > 1}
                watched={!!(current?.file ?? file).finished}
                onToggleWatched={toggleWatched}
                onPip={canPip ? togglePip : null}
                onCopyLink={remoteBackend ? copy : null}
                linkCopied={copied}
                onDetail={file.animeId != null ? () => leaveTo(`/anime/${file.animeId}`) : null}
                onComposeDanmaku={danmaku.ready ? openComposer : undefined}
              />
            </div>
          </div>
        )}

        {!immersive && !portrait && (
          <>
            <div style={{ gridArea: "in" }} className={cn("flex min-w-0 flex-col gap-4 pt-4", mobile && "px-4")}>
              <NowPlaying onToggleWatched={toggleWatched} file={file} slots={slots} playing={playing} />
              <MediaInfo file={file} detail={detail} slots={slots} />
            </div>

            <aside style={{ gridArea: "sd" }} className={cn("flex min-w-0 flex-col gap-[14px] self-start", !wide ? "mt-4" : layout === "theater" && "pt-[14px]", mobile && "w-full px-4")}>
              {/* B 站选集面板固定最高 436px，超出在面板内滚动 */}
              <EpisodePanel slots={slots} currentId={file.id} playing={playing} onPlay={playFile} className="flex max-h-[436px] flex-col" listClassName="min-h-0 flex-1" />
            </aside>

            {/* 右下角悬浮导航（与 B 站一致：40px 宽，图标 24px + 12px 文字）：小窗开关、回到顶部 */}
            {outOfView && !mobile && (
              <nav className="fixed right-[21px] bottom-[50px] z-30 flex w-10 flex-col gap-3 rounded-md bg-surface py-2 shadow-card">
                {[
                  { key: "mini", icon: <PictureInPicture2 />, label: t("player.miniPlayer"), on: !miniOff, onClick: () => setMiniOff(!miniOff) },
                  { key: "top", icon: <ArrowUpToLine />, label: t("player.backToTop"), on: false, onClick: () => scroller.current?.scrollTo({ top: 0, behavior: "smooth" }) },
                ].map((b) => (
                  <button
                    key={b.key}
                    aria-label={b.label}
                    aria-pressed={b.key === "mini" ? b.on : undefined}
                    className={cn("flex flex-col items-center gap-0.5 text-xs transition-colors hover:text-accent [&_svg]:size-6", b.on ? "text-accent" : "text-fg")}
                    onClick={b.onClick}
                  >
                    {b.icon}
                    {b.label}
                  </button>
                ))}
              </nav>
            )}
          </>
        )}
      </div>
      {/* 手机宽度的鼠标浏览器也走视频下方的入口，同样需要输入条 */}
      {(touch || mobile) && <DanmakuComposer open={composing} onClose={closeComposer} onSend={sendDanmaku} />}
      <DanmakuLoginPrompt
        open={loginPrompt}
        onClose={closeLoginPrompt}
        onLogin={() => {
          setLoginPrompt(false);
          leaveTo("/settings?focus=account");
        }}
      />
    </div>
  );
}
