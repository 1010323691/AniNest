import type { MediaFile } from "@/types/library";
import type { PlayEpisode } from "@/types/online";
import type { EpisodeRef } from "../online/online-store";

export interface CatalogItem {
  id: string;
  episodeRef: EpisodeRef;
  animeId: number;
  title: string;
  episode: number;
  path: string;
  position: number | null;
  duration: number | null;
  finished: boolean;
}

export type PlayerItem = MediaFile | CatalogItem;

export function catalogItem(ref: EpisodeRef, episode?: PlayEpisode): CatalogItem {
  return {
    id: ref.episodeKey, episodeRef: ref, animeId: ref.animeId, title: ref.animeTitle,
    episode: episode?.number ?? Number(ref.episodeKey.split(":")[1]), path: ref.episodeTitle ?? "",
    position: episode?.progress?.position ?? null, duration: episode?.progress?.duration ?? null,
    finished: episode?.progress?.finished ?? false,
  };
}
