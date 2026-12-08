import { useQuery } from "@tanstack/react-query";
import { type RefObject, useEffect, useState } from "react";
import { ipc } from "@/services/ipc";
import { isDesktopLocal, mediaHref, mediaUrl } from "@/services/runtime";
import type { MediaFile } from "@/types/library";
import type { Settings } from "@/types/settings";

export const isMac = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform || navigator.userAgent);

/** macOS 的 WebView（WKWebView）能直接播放的封装 */
const WEBKIT_PLAYABLE = /\.(mp4|m4v|mov)$/i;
const MKV = /\.mkv$/i;

/**
 * WebKit（macOS 桌面版的 WKWebView、Safari）：播不了 MKV，但原生支持 HLS。
 * 这时 MKV 改由服务端实时转封装成 HLS 播放（见 src-tauri/src/hls.rs）。
 * Chromium（Windows 的 WebView2、Chrome、Edge）能直接播 MKV，照旧读原文件
 */
export const remuxMkv = (() => {
  if (typeof document === "undefined" || typeof navigator === "undefined") return false;
  if (/Chrome\/|Chromium\/|Edg\//.test(navigator.userAgent)) return false;
  const v = document.createElement("video");
  return v.canPlayType("video/x-matroska") === "" && v.canPlayType("application/vnd.apple.mpegurl") !== "";
})();

/** Chromium 直接读 MKV 时能出声的音轨（Matroska CodecID） */
const CHROMIUM_AUDIO = /^A_(AAC|FLAC|OPUS|VORBIS|MPEG\/L3|PCM\/)/;

/** 浏览器直接读原文件时，这种音轨有没有声音。杜比的两种看浏览器自己怎么说（Windows 上的 Edge 能解） */
function directAudioPlays(codec: string): boolean {
  if (CHROMIUM_AUDIO.test(codec)) return true;
  const mime = codec === "A_AC3" ? 'audio/mp4; codecs="ac-3"' : codec === "A_EAC3" ? 'audio/mp4; codecs="ec-3"' : null;
  return mime !== null && document.createElement("video").canPlayType(mime) !== "";
}

/** Chromium 上要不要先问服务器主音轨是什么：读原文件的 MKV，且浏览器支持 MSE（hls.js 要用）。桌面本地版播不了时转 mpv，不走这条路 */
const probeAudio = (file: MediaFile) => !remuxMkv && MKV.test(file.path) && !isDesktopLocal() && typeof MediaSource !== "undefined";

export interface Playback {
  /** 直接交给 <video> 的地址；还在判断或改用 hls.js 时为空 */
  src: string | undefined;
  /** 要用 hls.js 播的播放列表地址 */
  hlsJs: string | null;
  /** hls.js 播不了：退回读原文件（有画面，可能没声音） */
  hlsFailed: () => void;
}

/**
 * 播放页的取流方式：
 * - WebKit 上的 MKV：服务端转封装的 HLS，浏览器原生播
 * - Chromium 上的 MKV，主音轨浏览器解不了（DTS、TrueHD、AC-3 等），而服务器能转码：音频转成 AAC 的 HLS，用 hls.js 播
 * - 其余读原文件
 */
export function usePlayback(file: MediaFile | null): Playback {
  const probe = !!file && probeAudio(file);
  const audio = useQuery({
    queryKey: ["media-audio", file?.id],
    queryFn: () => ipc.mediaAudio(file?.id ?? 0),
    enabled: probe,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  });
  const [failedId, setFailedId] = useState<number | null>(null);
  const none = { src: undefined, hlsJs: null, hlsFailed: () => {} };
  if (!file) return none;
  if (remuxMkv && MKV.test(file.path)) return { ...none, src: mediaHref(`/api/media/${file.id}/hls/index.m3u8`) };
  // 问不到（旧版服务器没有这个接口）就照旧读原文件
  if (probe && audio.isPending) return none;
  const codec = audio.data?.codec;
  if (probe && codec && audio.data?.canTranscode && !directAudioPlays(codec) && failedId !== file.id) {
    return { src: undefined, hlsJs: mediaHref(`/api/media/${file.id}/hls-aac/index.m3u8`), hlsFailed: () => setFailedId(file.id) };
  }
  return { ...none, src: mediaUrl(file.id) };
}

/** 用 hls.js 把播放列表接到 <video> 上（Chromium 没有原生 HLS）。hls.js 按需加载，用不到时不下载 */
export function useHlsJs(video: RefObject<HTMLVideoElement | null>, url: string | null, onFailed: () => void) {
  useEffect(() => {
    const el = video.current;
    if (!url || !el) return;
    let cancelled = false;
    let destroy = () => {};
    void import("hls.js/light")
      .then(({ default: Hls }) => {
        if (cancelled) return;
        if (!Hls.isSupported()) return onFailed();
        const hls = new Hls();
        destroy = () => hls.destroy();
        let recovered = false;
        hls.on(Hls.Events.ERROR, (_, data) => {
          if (!data.fatal) return;
          // 解码出错先让 hls.js 自己恢复一次，再不行才放弃
          if (data.type === Hls.ErrorTypes.MEDIA_ERROR && !recovered) {
            recovered = true;
            hls.recoverMediaError();
            return;
          }
          hls.destroy();
          onFailed();
        });
        hls.loadSource(url);
        hls.attachMedia(el);
      })
      .catch(onFailed);
    return () => {
      cancelled = true;
      destroy();
    };
    // onFailed 每次渲染都是新函数，不作为依赖
  }, [video, url]);
}

/**
 * 桌面版哪些情况用 mpv 独立窗口播放，其余都用播放页（见 docs/dev/adr/0008-unified-player.md）：
 * - 开了超分或插帧：这两项只能在 mpv 里做
 * - macOS 上不是 MP4 / MOV / MKV 的文件（MKV 转封装成 HLS 在播放页播）
 * 播放页遇到解码不了的编码时也会自动转到 mpv（见 web-player 的 onError），
 * 包括转封装不支持的 MKV（本机没有 ffmpeg 时的 DTS、TrueHD、MP3 音轨，没有 Cues 索引等）。网页版始终用播放页
 */
export function needsMpv(file: MediaFile, player: Settings["player"] | undefined): boolean {
  if (!isDesktopLocal()) return false;
  if (player?.upscale || player?.interpolation) return true;
  if (!isMac || WEBKIT_PLAYABLE.test(file.path)) return false;
  return !(remuxMkv && MKV.test(file.path));
}
