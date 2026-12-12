import { ipc } from "@/services/ipc";
import type { MediaFile } from "@/types/library";
import { beginSelection } from "../library/player-state";
import { useSourcePicker, type EpisodeRef } from "./online-store";

export const candidatesKey = (animeId: number, key: string, fallback?: number) => ["episode-candidates", animeId, key, fallback ?? null] as const;

/** 正式库里的一个文件（播放目标是本地时用来交给原播放链路） */
export async function localFile(animeId: number, mediaId: number): Promise<MediaFile | null> {
  const list = await ipc.listLibraryFiles(animeId, "").catch(() => [] as MediaFile[]);
  return list.find((f) => f.id === mediaId) ?? null;
}

export function selectEpisodeSource(ref: EpisodeRef) {
  beginSelection();
  useSourcePicker.setState({ target: ref });
}
