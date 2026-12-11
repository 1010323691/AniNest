import { useTranslation } from "react-i18next";
import type { Episode } from "@/types/anime";
import type { MediaFile } from "@/types/library";
import { useState, type ReactNode } from "react";
import { useIsTouch } from "@/hooks/useMedia";
import { EpisodeSheet, EpisodeTile, OtherFiles, SectionHead, fileDetail, type LibraryPlayback } from "@/features/library/episodes";
import type { OnlineEpisodes } from "@/features/online/online-entry";
import { episodeLabel } from "@/features/online/online-store";
import type { PlayCatalog } from "@/types/online";

export interface EpisodeItem {
  key: string;
  n: number;
  special: boolean;
  title: string;
  airdate: string | null;
  aired: boolean;
  watched: boolean;
  file?: MediaFile;
}

/** 详情页先显示已有章节，在线目录补齐缺集和特别篇。正式文件只关联同号正片。 */
export function episodeTiles(episodes: Episode[], files: MediaFile[], next?: number, catalog?: PlayCatalog) {
  const today = new Date(Date.now() + 9 * 3600_000).toISOString().slice(0, 10);
  const items = new Map<string, EpisodeItem>();
  for (const e of episodes) {
    const n = e.ep ?? e.sort;
    const key = `ep:${n}`;
    const aired = (!e.airdate || e.airdate <= today) && (next == null || e.ep == null || e.ep < next);
    items.set(key, { key, n, special: false, title: e.nameCn || e.name, airdate: e.airdate, aired, watched: false });
  }
  for (const e of catalog?.episodes ?? []) {
    const chapter = items.get(e.key);
    const special = e.kind === "sp";
    const aired = (e.airdate ? e.airdate <= today : e.aired) && (special || next == null || e.number < next);
    items.set(e.key, {
      key: e.key,
      n: e.number,
      special,
      title: e.title || chapter?.title || "",
      airdate: e.airdate ?? chapter?.airdate ?? null,
      aired: e.localMediaId != null || (chapter?.aired ?? aired),
      watched: !!e.progress?.finished,
    });
  }
  for (const file of files) {
    const item = file.episode == null ? undefined : items.get(`ep:${file.episode}`);
    if (item && (!item.file || (item.file.missing && !file.missing))) {
      item.file = file;
      item.aired = true;
    }
  }
  const tiles = [...items.values()];
  if (catalog) tiles.sort((a, b) => Number(a.special) - Number(b.special) || a.n - b.n);
  const shown = new Set(tiles.map((item) => item.file?.id));
  return { tiles, others: files.filter((f) => !shown.has(f.id)) };
}

/**
 * 剧集网格：媒体库里已有的集高亮并可点击播放，已找到资源的集用强调色描边，未播出的集变淡。
 * `next`：已知精确时刻时下一集的集数，它及之后的集都还没播。
 * 对不上剧集列表的本地文件（无集号、集号超出列表）放在下面的「其他文件」。
 */
export function EpisodeGrid({
  episodes,
  found,
  next,
  pb,
  action,
  stats,
  online,
}: {
  episodes: Episode[];
  found: number[];
  next?: number;
  pb: LibraryPlayback;
  action?: ReactNode;
  stats?: string;
  online?: OnlineEpisodes;
}) {
  const { t } = useTranslation();
  // 触屏没有悬停提示：点格子打开单集抽屉，在抽屉里播放 / 标记 / 删除
  const touch = useIsTouch();
  const [detail, setDetail] = useState<string | null>(null);
  const foundSet = new Set(found);
  const { tiles, others } = episodeTiles(episodes, pb.list, next, online?.catalog);
  const detailTile = tiles.find((x) => x.key === detail);

  return (
    <div className="flex flex-col gap-8">
      {tiles.length > 0 && (
        <section>
          <SectionHead title={t("anime.episodes")} note={stats} action={action} />
          <div className="grid grid-cols-[repeat(auto-fill,minmax(56px,1fr))] gap-2 mobile:grid-cols-6">
            {tiles.map(({ key, n, special, title, airdate, aired, file, watched }) => {
              const label = episodeLabel(key, t);
              const head = [label, title, airdate].filter(Boolean).join(" · ");
              const play = online ? () => online.playKey(key, title) : undefined;
              return (
                <EpisodeTile
                  key={key}
                  label={special ? label : n}
                  tooltip={
                    <span className="block max-w-96 break-all">
                      {head}
                      {file && <span className="mt-0.5 block text-fg-muted">{fileDetail(file, t)}</span>}
                    </span>
                  }
                  file={file}
                  playing={!!file && pb.playingId === file.id}
                  isNext={!!file && pb.next?.id === file.id}
                  canPlay={pb.canPlay}
                  onPlay={play ?? pb.play}
                  found={!special && foundSet.has(n)}
                  aired={aired}
                  onDetail={touch ? () => setDetail(key) : undefined}
                  onOnline={play}
                  onlineWatched={watched}
                />
              );
            })}
          </div>
        </section>
      )}
      {touch && (
        <EpisodeSheet
          open={!!detailTile}
          onOpenChange={(v) => !v && setDetail(null)}
          title={detailTile ? [episodeLabel(detailTile.key, t), detailTile.title].filter(Boolean).join(" · ") : ""}
          airdate={detailTile?.airdate}
          aired={!!detailTile?.aired}
          found={!!detailTile && !detailTile.special && foundSet.has(detailTile.n)}
          file={detailTile?.file}
          pb={pb}
          onOnline={online && detailTile ? () => online.playKey(detailTile.key, detailTile.title) : undefined}
        />
      )}
      {/* 没有剧集列表时「其他文件」就是第一块，操作放在它的标题旁 */}
      <OtherFiles title={tiles.length ? t("library.otherFiles") : t("anime.episodes")} files={others} pb={pb} action={tiles.length ? undefined : action} />
    </div>
  );
}
