import type { TFunction } from "i18next";
import { create } from "zustand";
import type { Candidate, LeaseView } from "@/types/online";

/** 一集的播放请求：番剧 ID + 规范剧集键（`ep:12`、`sp:1`） */
export interface EpisodeRef {
  animeId: number;
  episodeKey: string;
  /** 番剧名（显示用） */
  animeTitle: string;
  /** 集名（显示用，可空） */
  episodeTitle?: string;
  /** 正式文件终态不兼容时的显式回退：失败的媒体 ID */
  fallbackMediaId?: number;
  /** 同集换源时优先使用刚才的播放位置 */
  resumeAt?: number;
  startPaused?: boolean;
}

/** 选源面板：打开时是哪一集 */
export const useSourcePicker = create<{ target: EpisodeRef | null }>(() => ({ target: null }));

export interface OnlineSession {
  ref: EpisodeRef;
  candidateId: string;
  candidate?: Candidate;
  lease: LeaseView;
}

export const newIdemKey = () =>
  typeof crypto !== "undefined" && "randomUUID" in crypto ? crypto.randomUUID() : `${Date.now().toString(36)}${Math.random().toString(36).slice(2)}`;

// 同源新标签页会复制 sessionStorage。只在本页面内复用标识，让重测和播放接管共享归属。
export const clientId = newIdemKey();

/** 显示用的集名：「第 12 集」「SP1」 */
export function episodeLabel(key: string, t: TFunction): string {
  const [kind, n] = key.split(":");
  return kind === "sp" ? t("online.spN", { n }) : t("anime.episodeN", { n });
}
