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

/**
 * 触屏网页从详情页打开选源时压的历史记录。
 * iOS Safari 右滑返回显示的是压记录那一刻拍下的页面截图：等播放页打开再压，截图里会留着选源窗口，
 * 返回后要过几秒才撤。所以在选源窗口画出来之前先压，选好源后由播放页接管这条记录，不再另压。
 * pushed：记录还在且归选源面板（或等播放页接管）；ignorePop：选源面板自己撤记录引起的那次 popstate；
 * playerUnwinding：播放页关闭时撤记录的后退还没落地，这时压记录会被那次后退吃掉。
 */
export const pickerHistory = { pushed: false, ignorePop: false, playerUnwinding: false };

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
