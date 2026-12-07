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

/** 播放页的视频地址：WebKit 上的 MKV 用转封装的 HLS，其余读原文件 */
export function videoSrc(file: MediaFile): string {
  return remuxMkv && MKV.test(file.path) ? mediaHref(`/api/media/${file.id}/hls/index.m3u8`) : mediaUrl(file.id);
}

/**
 * 桌面版哪些情况用 mpv 独立窗口播放，其余都用播放页（见 docs/dev/adr/0008-unified-player.md）：
 * - 开了超分或插帧：这两项只能在 mpv 里做
 * - macOS 上不是 MP4 / MOV / MKV 的文件（MKV 转封装成 HLS 在播放页播）
 * 播放页遇到解码不了的编码时也会自动转到 mpv（见 web-player 的 onError），
 * 包括转封装不支持的 MKV（DTS、TrueHD、AC-3 音轨，没有 Cues 索引等）。网页版始终用播放页
 */
export function needsMpv(file: MediaFile, player: Settings["player"] | undefined): boolean {
  if (!isDesktopLocal()) return false;
  if (player?.upscale || player?.interpolation) return true;
  if (!isMac || WEBKIT_PLAYABLE.test(file.path)) return false;
  return !(remuxMkv && MKV.test(file.path));
}
