import { isTauri } from "@/services/runtime";
import type { MediaFile } from "@/types/library";
import type { Settings } from "@/types/settings";

export const isMac = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform || navigator.userAgent);

/** macOS 的 WebView（WKWebView）能直接播放的封装；MKV 等其他封装交给 mpv */
const WEBKIT_PLAYABLE = /\.(mp4|m4v|mov)$/i;

/**
 * 桌面版哪些情况用 mpv 独立窗口播放，其余都用播放页（见 docs/dev/adr/0008-unified-player.md）：
 * - 开了超分或插帧：这两项只能在 mpv 里做
 * - macOS 上不是 MP4 / MOV 的文件
 * 播放页遇到解码不了的编码时也会自动转到 mpv（见 web-player 的 onError）。网页版始终用播放页
 */
export function needsMpv(file: MediaFile, player: Settings["player"] | undefined): boolean {
  if (!isTauri) return false;
  if (player?.upscale || player?.interpolation) return true;
  return isMac && !WEBKIT_PLAYABLE.test(file.path);
}
