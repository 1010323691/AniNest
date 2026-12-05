import { useEffect, useState, type RefObject } from "react";
import { ipc } from "@/services/ipc";
import type { SubtitleLanguage } from "@/types/settings";
import type { MediaFile, SubtitleTrack } from "@/types/library";

/** 关闭字幕 */
export const SUB_OFF = "off";

type Remembered = { off: true } | { off: false; label: string; lang: string | null };

const storageKey = (f: MediaFile) => `aninest.subtitle.${f.animeId != null ? `a:${f.animeId}` : `t:${f.title}`}`;

/** 外挂字幕的标签含集号以外的文件名后缀（如「zh-Hans.ass」），各集一致，可直接比较 */
function remembered(f: MediaFile): Remembered | null {
  try {
    const raw = localStorage.getItem(storageKey(f));
    return raw ? (JSON.parse(raw) as Remembered) : null;
  } catch {
    return null;
  }
}

/** 按番记住网页版选的字幕（与桌面版 mpv 的记忆各自独立） */
export function rememberSubtitle(f: MediaFile, track: SubtitleTrack | null) {
  const value: Remembered = track ? { off: false, label: track.label, lang: track.lang } : { off: true };
  try {
    localStorage.setItem(storageKey(f), JSON.stringify(value));
  } catch {
    // 隐私模式等存不了时忽略
  }
}

/**
 * 默认字幕：这部番上次选的 → 追番设置里的字幕语言（繁 / 简）→ 容器标记的默认轨道 → 第一条。
 * 返回轨道 ID 或 SUB_OFF。
 */
export function pickSubtitle(tracks: SubtitleTrack[], memory: Remembered | null, prefer: SubtitleLanguage): string {
  if (!tracks.length) return SUB_OFF;
  if (memory?.off) return SUB_OFF;
  if (memory && !memory.off) {
    const same = tracks.find((t) => t.label === memory.label) ?? (memory.lang ? tracks.find((t) => t.lang === memory.lang) : undefined);
    if (same) return same.id;
  }
  const order = prefer === "zh-Hant" ? ["zh-Hant", "zh", "zh-Hans"] : ["zh-Hans", "zh", "zh-Hant"];
  for (const lang of order) {
    const hit = tracks.find((t) => t.lang === lang);
    if (hit) return hit.id;
  }
  return (tracks.find((t) => t.default) ?? tracks[0])?.id ?? SUB_OFF;
}

export const subtitleUrl = (mediaId: number, trackId: string) => `${window.location.origin}/api/media/${mediaId}/subtitles/${encodeURIComponent(trackId)}`;

/** 列出当前文件的字幕并选出默认的一条 */
export function useSubtitleTracks(file: MediaFile | null, prefer: SubtitleLanguage) {
  const [tracks, setTracks] = useState<SubtitleTrack[]>([]);
  const [selected, setSelected] = useState<string>(SUB_OFF);
  useEffect(() => {
    setTracks([]);
    setSelected(SUB_OFF);
    if (!file) return;
    let alive = true;
    ipc
      .listSubtitles(file.id)
      .then((list) => {
        if (!alive) return;
        setTracks(list);
        setSelected(pickSubtitle(list, remembered(file), prefer));
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
    // 偏好变化不重新选：只在换文件时决定默认字幕
  }, [file]);
  return { tracks, selected, setSelected };
}

/**
 * ASS 字幕交给 JASSUB（libass 的 WebAssembly 版）画在视频上方；按需加载，不影响其他页面的体积。
 * 字体：MKV 附带的字体全部预载，其余找不到的字用服务器上的中文后备字体。
 */
export function useAssRenderer(video: RefObject<HTMLVideoElement | null>, file: MediaFile | null, track: SubtitleTrack | null) {
  const [state, setState] = useState<"idle" | "loading" | "error">("idle");
  useEffect(() => {
    const el = video.current;
    if (!__WEB_SUBTITLES__ || !file || !el || track?.format !== "ass") {
      setState("idle");
      return;
    }
    let alive = true;
    let instance: { destroy: () => Promise<void> } | null = null;
    setState("loading");
    (async () => {
      const [{ default: JASSUB }, fonts] = await Promise.all([(__WEB_SUBTITLES__ ? import("jassub") : Promise.reject(new Error("jassub not bundled"))), ipc.subtitleFonts(file.id).catch(() => null)]);
      // 先取一次字幕：内封字幕要在服务端抽取，失败时能提示，而不是静默没有字幕
      const res = await fetch(subtitleUrl(file.id, track.id));
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const subContent = await res.text();
      if (!alive) return;
      const abs = (u: string) => new URL(u, window.location.origin).href;
      const fallback = fonts?.fallback;
      instance = new JASSUB({
        video: el,
        subContent,
        fonts: (fonts?.attachments ?? []).map(abs),
        availableFonts: fallback ? { [fallback.name]: abs(fallback.url) } : undefined,
        defaultFont: fallback?.name,
        // 没有后备字体时才去查本机字体（Chrome 会弹权限提示）
        queryFonts: fallback ? false : "local",
      });
      setState("idle");
    })().catch(() => alive && setState("error"));
    return () => {
      alive = false;
      void instance?.destroy().catch(() => {});
    };
  }, [video, file, track]);
  return state;
}
