import { TOUCH_QUERY } from "@/hooks/useMedia";
import { ipc } from "@/services/ipc";
import { isAndroid } from "@/services/runtime";
import type { MediaFile } from "@/types/library";
import { beginSelection, useWebPlayer } from "../library/player-state";
import { pickerHistory, useSourcePicker, type EpisodeRef } from "./online-store";

export const candidatesKey = (animeId: number, key: string, fallback?: number) => ["episode-candidates", animeId, key, fallback ?? null] as const;

/** 正式库里的一个文件（播放目标是本地时用来交给原播放链路） */
export async function localFile(animeId: number, mediaId: number): Promise<MediaFile | null> {
  const list = await ipc.listLibraryFiles(animeId, "").catch(() => [] as MediaFile[]);
  return list.find((f) => f.id === mediaId) ?? null;
}

export function selectEpisodeSource(ref: EpisodeRef) {
  beginSelection();
  // 只在详情页（播放页没开）第一次打开时压；播放页里换集沿用播放页自己的记录。
  // 安卓 App 的返回键另有处理，这里不动。
  if (!isAndroid && !useWebPlayer.getState().source && !useSourcePicker.getState().target
    && !pickerHistory.pushed && !pickerHistory.ignorePop && !pickerHistory.playerUnwinding && window.matchMedia(TOUCH_QUERY).matches) {
    window.history.pushState({ aninestPicker: true }, "");
    pickerHistory.pushed = true;
  }
  useSourcePicker.setState({ target: ref });
}
