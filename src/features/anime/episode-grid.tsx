import { useTranslation } from "react-i18next";
import type { Episode } from "@/types/anime";
import type { MediaFile } from "@/types/library";
import { useState, type ReactNode } from "react";
import { useIsTouch } from "@/hooks/useMedia";
import { EpisodeSheet, EpisodeTile, OtherFiles, SectionHead, fileDetail, type LibraryPlayback } from "@/features/library/episodes";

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
  /** 在线追番模式：没有本地文件的已播集在线选源播放；`watched` 是共享剧集进度里看完的集 */
  online?: { play: (n: number, title: string) => void; watched: Set<number> };
}) {
  const { t } = useTranslation();
  // 触屏没有悬停提示：点格子打开单集抽屉，在抽屉里播放 / 标记 / 删除
  const touch = useIsTouch();
  const [detail, setDetail] = useState<number | null>(null);
  const foundSet = new Set(found);
  // Bangumi 的放送日期是日本日期：按日本时间（UTC+9）的今天比较，不受本地时区影响
  const todayStr = new Date(Date.now() + 9 * 3600_000).toISOString().slice(0, 10);

  // 同一集有多个文件时优先取存在的那个
  const byEpisode = new Map<number, MediaFile>();
  for (const f of pb.list) {
    if (f.episode == null) continue;
    const cur = byEpisode.get(f.episode);
    if (!cur || (cur.missing && !f.missing)) byEpisode.set(f.episode, f);
  }
  const shown = new Set<number>();
  const tiles = episodes.map((e) => {
    const n = e.ep ?? e.sort;
    const key = n;
    const file = byEpisode.get(key);
    if (file) shown.add(file.id);
    return { e, n, key, file };
  });
  const others = pb.list.filter((f) => !shown.has(f.id));

  return (
    <div className="flex flex-col gap-8">
      {episodes.length > 0 && (
        <section>
          <SectionHead title={t("anime.episodes")} note={stats} action={action} />
          <div className="grid grid-cols-[repeat(auto-fill,minmax(56px,1fr))] gap-2 mobile:grid-cols-6">
            {tiles.map(({ e, n, key, file }) => {
              const aired = (!e.airdate || e.airdate <= todayStr) && (next == null || e.ep == null || e.ep < next);
              const label = e.nameCn || e.name;
              const head = [t("anime.episodeN", { n }), label, e.airdate].filter(Boolean).join(" · ");
              return (
                <EpisodeTile
                  key={e.id}
                  label={n}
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
                  onPlay={online ? () => online.play(n, label) : pb.play}
                  found={foundSet.has(key)}
                  aired={aired || !!file}
                  onDetail={touch ? () => setDetail(e.id) : undefined}
                  onOnline={online ? () => online.play(n, label) : undefined}
                  onlineWatched={online?.watched.has(n)}
                />
              );
            })}
          </div>
        </section>
      )}
      {touch &&
        (() => {
          const tile = tiles.find((x) => x.e.id === detail);
          const e = tile?.e;
          const label = e && (e.nameCn || e.name);
          return (
            <EpisodeSheet
              open={!!tile}
              onOpenChange={(v) => !v && setDetail(null)}
              title={tile ? [t("anime.episodeN", { n: tile.n }), label].filter(Boolean).join(" · ") : ""}
              airdate={e?.airdate}
              aired={!!e && (!e.airdate || e.airdate <= todayStr) && (next == null || e.ep == null || e.ep < next)}
              found={!!tile && foundSet.has(tile.key)}
              file={tile?.file}
              pb={pb}
              onOnline={online && tile ? () => online.play(tile.n, label ?? "") : undefined}
            />
          );
        })()}
      {/* 没有剧集列表时「其他文件」就是第一块，操作放在它的标题旁 */}
      <OtherFiles title={episodes.length ? t("library.otherFiles") : t("anime.episodes")} files={others} pb={pb} action={episodes.length ? undefined : action} />
    </div>
  );
}
