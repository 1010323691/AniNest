import type { TFunction } from "i18next";
import { displayName, isCompleted, type Subscription } from "@/types/anime";
import type { LibraryEntry } from "@/types/library";

/**
 * 「我的番剧」里的一部番：追番列表与媒体库按 Bangumi 条目合成一项。
 * 已追还没下载的只有 `sub`，有文件没追的只有 `local`，未识别的本地番按标题成项（`animeId` 为空）。
 */
export interface ShelfItem {
  key: string;
  animeId: number | null;
  title: string;
  cover: string | null;
  sub?: Subscription;
  local?: LibraryEntry;
}

export function mergeShelf(subs: readonly Subscription[], entries: readonly LibraryEntry[]): ShelfItem[] {
  const items = new Map<string, ShelfItem>();
  for (const s of subs) {
    items.set(`a:${s.animeId}`, { key: `a:${s.animeId}`, animeId: s.animeId, title: displayName(s.anime), cover: s.anime.cover, sub: s });
  }
  for (const e of entries) {
    const key = e.animeId != null ? `a:${e.animeId}` : `t:${e.title}`;
    const hit = items.get(key);
    if (hit) hit.local = e;
    else items.set(key, { key, animeId: e.animeId, title: e.title, cover: e.cover, local: e });
  }
  return [...items.values()];
}

export type ShelfFilter = "all" | "airing" | "unfinished" | "finished" | "unmatched" | "missing" | "error" | "archived";
export type ShelfSort = "played" | "added" | "title" | "size";

/** 固定显示的筛选；其余只在数量大于 0 时出现 */
export const ALWAYS_SHOWN: readonly ShelfFilter[] = ["all", "airing", "unfinished", "finished"];
export const FILTERS: readonly ShelfFilter[] = ["all", "airing", "unfinished", "finished", "unmatched", "missing", "error", "archived"];

/** 「全部」不含已归档、且本地没有文件的番：归档后留下文件的，当普通藏品留在网格里 */
export function matchesFilter(item: ShelfItem, filter: ShelfFilter): boolean {
  const { sub, local } = item;
  const archived = sub?.archivedAt != null;
  switch (filter) {
    case "all":
      return !archived || !!local;
    case "airing":
      return !!sub && !archived && sub.status !== "paused" && !isCompleted(sub.anime);
    case "unfinished":
      return !!local && local.unwatched > 0;
    case "finished":
      return !!local && local.unwatched === 0 && local.watched > 0;
    case "unmatched":
      return item.animeId == null;
    case "missing":
      return !!sub && sub.missingEpisodes.length > 0;
    case "error":
      return !!sub?.lastError;
    case "archived":
      return archived;
  }
}

/** 检索用的归一化：全半角、大小写统一，去掉空白与标点 */
export const normalize = (s: string) => s.normalize("NFKC").toLowerCase().replace(/[\s\p{P}\p{S}]+/gu, "");

export function matchesSearch(item: ShelfItem, keyword: string): boolean {
  const k = normalize(keyword);
  if (!k) return true;
  const names = [item.title, item.local?.title, item.sub?.anime.name, item.sub?.anime.nameCn, item.sub?.keyword];
  return names.some((n) => n && normalize(n).includes(k));
}

/** 后端时间：SQLite 的 `YYYY-MM-DD HH:MM:SS`（UTC）或 ISO 字符串，统一成毫秒 */
export function timeOf(s: string | null | undefined): number {
  if (!s) return 0;
  const t = Date.parse(s.includes("T") ? s : `${s.replace(" ", "T")}Z`);
  return Number.isNaN(t) ? 0 : t;
}

/** 最近添加：本地最新入库的一集，或追番的时间，取较晚的 */
const addedAt = (i: ShelfItem) => Math.max(timeOf(i.local?.lastAdded), timeOf(i.sub?.createdAt));

export function sortShelf(list: ShelfItem[], sort: ShelfSort): ShelfItem[] {
  const byTitle = (a: ShelfItem, b: ShelfItem) => a.title.localeCompare(b.title, "zh-Hans-CN");
  const cmp: Record<ShelfSort, (a: ShelfItem, b: ShelfItem) => number> = {
    // 最近播放的在前；没播过的按最近添加（刚追的番、刚到的新集靠前）
    played: (a, b) => timeOf(b.local?.lastPlayed) - timeOf(a.local?.lastPlayed) || addedAt(b) - addedAt(a) || byTitle(a, b),
    added: (a, b) => addedAt(b) - addedAt(a) || byTitle(a, b),
    title: byTitle,
    // 没有文件的排在最后
    size: (a, b) => (b.local?.totalSize ?? -1) - (a.local?.totalSize ?? -1) || byTitle(a, b),
  };
  return [...list].sort(cmp[sort]);
}

/** 追番卡片的副标题：状态优先（归档、暂停、出错、缺集），否则显示下载进度与未看集数 */
export function subscriptionMeta(s: Subscription, t: TFunction, online = false): string {
  if (s.archivedAt) return t("follow.archived");
  if (s.status === "paused") return t("follow.paused");
  if (s.lastError) return t("subscription.hasError");
  if (s.missingEpisodes.length) return t("subscription.missingCount", { count: s.missingEpisodes.length });
  const have = s.downloadedEpisodes.length;
  // 在线追番模式不自动找资源下载：没有本地文件时写「在线追番」
  if (have === 0 && (online || s.selectedEpisodes.length === 0)) return isCompleted(s.anime) ? t("subscription.finished") : online ? t("online.following") : t("subscription.searching");
  const total = s.anime.eps;
  const progress = total != null && total > 0
    ? t("subscription.downloadProgress", { downloaded: have, total })
    : t("subscription.downloadedCount", { count: have });
  const unwatched = Math.max(have - s.watchedCount, 0);
  return unwatched > 0 ? `${progress} · ${t("subscription.unwatched", { count: unwatched })}` : progress;
}
