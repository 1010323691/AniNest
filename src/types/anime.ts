
export interface AnimeSummary {
  id: number;
  name: string;
  nameCn: string;
  cover: string | null;
  airDate: string | null;
  airWeekday: number | null;
  score: number | null;
  rank: number | null;
  eps: number | null;
  platform: string | null;
  popularity: number;
  /** 精确放送信息（来自 bangumi-data，可能没有） */
  airing?: Airing;
}

/** 放送信息：时刻为 Unix 秒 */
export interface Airing {
  /** 首播时刻；每周放送时为周期起点 */
  start: number;
  weekly: boolean;
  /** 已完结的时刻 */
  end: number | null;
}

export interface Episode {
  id: number;
  sort: number;
  ep: number | null;
  name: string;
  nameCn: string;
  airdate: string | null;
  duration: string | null;
}

/** 缓存优先返回的列表：stale 表示已超过更新周期，界面先显示再请求最新 */
export interface Cached<T> {
  data: T;
  /** 抓取时间（Unix 秒） */
  fetchedAt: number;
  stale: boolean;
}

/** 列表获取进度（按请求页数）；total 为预计总页数 */
export interface ListProgress {
  done: number;
  total: number;
  items: number;
  /** 季度列表已取到的部分（按热度排好）：取到一页就先显示；放送日历没有 */
  preview?: AnimeSummary[];
}

/** cached：有缓存就用；refresh：缓存超过更新周期才请求；force：手动更新，缓存超过 5 分钟就请求 */
export type FetchMode = "cached" | "refresh" | "force";

export interface CalendarDay {
  weekday: number;
  items: AnimeSummary[];
}

export interface Page<T> {
  items: T[];
  total: number;
  offset: number;
  /** 下一页的起点；结果经过筛选时不等于 offset + items.length，没有更多时为空 */
  nextOffset: number | null;
}

export type SubscriptionStatus = "active" | "paused";

export interface Subscription {
  id: number;
  animeId: number;
  status: SubscriptionStatus;
  feedUrl: string | null;
  customFeedUrl: string | null;
  keyword: string;
  groupName: string | null;
  resolution: string | null;
  subtitle: string | null;
  includeWords: string;
  excludeWords: string;
  createdAt: string;
  lastCheckedAt: string | null;
  lastError: string | null;
  /** 需要留意的提示（不是错误），例如来源未确认 */
  lastNotice: string | null;
  /** 手动集数偏移；null 表示自动 */
  episodeOffset: number | null;
  /** 根据 Bangumi 章节自动推算的偏移 */
  autoOffset: number | null;
  offsetSource: "direct" | "chain" | null;
  /** 从第几集开始追；null 为全部 */
  startEpisode: number | null;
  rangeConfirmed?: boolean;
  /** 从账号同步来、还没确认在这台设备上下载。旧版服务端没有 */
  downloadHold?: boolean;
  /** 跳过的集，如「3,7-9」 */
  skippedEpisodes: string;
  /** 包含词满足任一即可 */
  includeAny: boolean;
  /** 归档时刻；归档的订阅同时暂停 */
  archivedAt: string | null;
  /** 指定的版本「清晰度|字幕|字幕形式」，与 groupName 一起生效；null 为不限定 */
  pinnedVersion: string | null;
  /** 追番后在弹窗里接受的降级档位，逗号分隔（unknown / zh-Hant / zh-Hans / 2160p / 1080p / 720p） */
  acceptedDowngrade: string;
  anime: AnimeSummary;
  releaseCount: number;
  selectedEpisodes: number[];
  /** 媒体库里已有的集 */
  downloadedEpisodes: number[];
  /** 已看完的集数 */
  watchedCount: number;
  /** 最近一次保存剧集进度的时间（本地与在线合并）；旧版服务端没有 */
  lastWatchedAt?: string | null;
  /** 已播出的集数（推算） */
  airedEpisodes: number | null;
  /** 播出两天以上仍没有找到符合要求版本的集 */
  missingEpisodes: number[];
}

export interface AnimeDetail extends AnimeSummary {
  summary: string;
  tags: string[];
  episodes: Episode[];
  subscription: Subscription | null;
  /** 资料的抓取时间（Unix 秒）；只有本地保存的基本资料时为 0。旧版服务端没有 */
  fetchedAt?: number;
  /** 资料已过更新周期或不完整。旧版服务端没有 */
  stale?: boolean;
}

/** 访问 Bangumi 失败在哪一环；status 为 HTTP 状态码，没收到响应时为空 */
export interface FetchIssue {
  kind: "noConnection" | "noResponse" | "server" | "rejected" | "notFound" | "badContent";
  status: number | null;
}

/** 一部番的资料访问到哪一步了；active 为空表示已经失败 */
export interface FetchStatus {
  part: "subject" | "episodes";
  active: "official" | "mirror" | null;
  official: FetchIssue | null;
  mirror: FetchIssue | null;
}

export interface Release {
  id: number;
  title: string;
  groupName: string | null;
  episode: number | null;
  resolution: string | null;
  subtitle: string | null;
  size: number | null;
  publishedAt: string | null;
  status: "available" | "selected" | "ignored";
  isBatch: boolean;
  /** 合集的结束集 */
  epTo: number | null;
  subFormat: "internal" | "embedded" | "external" | null;
  codec: string | null;
  source: string | null;
  version: number;
  /** 用户手动选择的版本 */
  locked: boolean;
  /** 自动选择的理由，如「口碑字幕组 · 简繁内封 · 1080p」 */
  probeState?: "testing" | "pending" | "quiet" | "timeout" | "measured" | null;
  probeRate?: number | null;
  selectReason: string | null;
  /** 番名未完全确认的资源不会自动下载 */
  trusted: boolean;
  /** 资源来自哪个站点；自定义 RSS 为 null */
  /** 资源站 id */
  site: string | null;
  alternateEpisode: number | null;
  alternateEpTo: number | null;
  episodePending: boolean;
  /** 这个版本的下载进展；还没有下载任务为 null */
  downloadState: "downloaded" | "downloading" | "failed" | null;
}

export interface GroupSummary {
  name: string;
  tier: "a" | "b" | "unknown";
  latestEpisode: number | null;
  lastPublishedAt: string | null;
  resolutions: string[];
  subtitles: string[];
  releaseCount: number;
  /** 按清晰度、字幕语言、字幕形式区分的版本 */
  versions: GroupVersion[];
}

/** 字幕组下的一个版本（未标注的项为 null） */
export interface GroupVersion {
  key: string;
  resolution: string | null;
  subtitle: string | null;
  subFormat: Release["subFormat"];
  /** 已有的集号（合集展开） */
  episodes: number[];
  latestEpisode: number | null;
  hasBatch: boolean;
  releaseCount: number;
}

/** 追番时选的下载范围：第 start 到第 end 集（end 为空表示不限） */
export interface EpisodeRange {
  start: number;
  end: number | null;
}

/** 追番前搜索资源的进度（指定字幕组模式） */
export interface DraftStatus {
  checked: boolean;
  error: string | null;
  notice: string | null;
  groups: GroupSummary[];
}

export interface SubscriptionPatch {
  status?: SubscriptionStatus;
  keyword?: string;
  customFeedUrl?: string;
  groupName?: string;
  resolution?: string;
  subtitle?: string;
  includeWords?: string;
  excludeWords?: string;
  /** 负数表示恢复自动 */
  episodeOffset?: number;
  /** 0 表示全部 */
  startEpisode?: number;
  confirmRange?: boolean;
  skippedEpisodes?: string;
  includeAny?: boolean;
  archived?: boolean;
  /** 接受的降级档位，逗号分隔；空串为撤销 */
  acceptedDowngrade?: string;
}

export interface ImportReport {
  added: number;
  skipped: number;
  failed: string[];
}

export interface RefreshOutcome {
  newReleases: number;
  selected: number;
}

export function displayName(a: Pick<AnimeSummary, "name" | "nameCn">): string {
  return a.nameCn.trim() || a.name;
}

const CN_DIGITS = "零一二三四五六七八九";
/** 一到九十九的中文数字或阿拉伯数字 */
function parseCount(s: string): number | null {
  if (/^\d+$/.test(s)) return Number(s);
  const m = /^([一二三四五六七八九])?(十)?([一二三四五六七八九])?$/.exec(s);
  if (!m || (!m[2] && m[1] && m[3])) return null;
  const tens = m[2] ? (m[1] ? CN_DIGITS.indexOf(m[1]) : 1) : 0;
  const ones = m[3] ? CN_DIGITS.indexOf(m[3]) : m[2] ? 0 : m[1] ? CN_DIGITS.indexOf(m[1]) : 0;
  return tens * 10 + ones || null;
}

const SEASON_MARKERS = [/第\s*([一二三四五六七八九十\d]+)\s*(?:[季期]|部(?!分))/, /\bseason\s*(\d+)/i, /\b(\d+)(?:st|nd|rd|th)\s+season/i, /\bs(\d{1,2})\b/i];

/** 番名里写的季数（第二季、第3期、Season 2、2nd Season、S2；「第2部分」是同一季的下半部分，不算）；中文名、原名都没写时为第 1 季 */
export function titleSeason(a: Pick<AnimeSummary, "name" | "nameCn">): number {
  for (const title of [a.nameCn, a.name]) {
    for (const re of SEASON_MARKERS) {
      const n = re.exec(title)?.[1];
      const value = n ? parseCount(n) : null;
      if (value) return value;
    }
  }
  return 1;
}

/**
 * 按开播日与每周一集推算已播集数；未开播、已播完或缺少日期、集数时为 null。
 * 列表接口不提供已播集数，逐部查分集会大量增加请求，所以只做推算（停播、一次播两集时可能差一两集）。
 */
export function airedEps(a: Pick<AnimeSummary, "airDate" | "eps" | "airing">, now = new Date()): number | null {
  if (!a.airDate || !a.eps) return null;
  if (ended(a, now)) return null;
  // 有精确放送时刻时按时刻算，不会在播出前就多算一集
  const aired = a.airing?.weekly ? weeklyCount(a.airing.start, now) : weeksSince(a.airDate, now);
  return aired != null && aired > 0 && aired < a.eps ? aired : null;
}

const WEEK_MS = 7 * 86_400_000;

/** 按每周放送算到 `now` 为止播了几集；未开播为 0 */
export function weeklyCount(start: number, now = new Date()): number {
  const elapsed = now.getTime() - start * 1000;
  return elapsed < 0 ? 0 : Math.floor(elapsed / WEEK_MS) + 1;
}

/** 已知完结时刻（bangumi-data）且已过 */
function ended(a: Pick<AnimeSummary, "airing">, now: Date): boolean {
  return a.airing?.end != null && a.airing.end * 1000 <= now.getTime();
}

/** 是否已完结：已知完结时刻已过；否则按开播日 + 总集数周 + 一周缓冲推算（与后端判断一致）；缺少日期或集数时视为更新中 */
export function isCompleted(a: Pick<AnimeSummary, "airDate" | "eps" | "airing">, now = new Date()): boolean {
  if (ended(a, now)) return true;
  const [y, m, d] = (a.airDate ?? "").split("-").map(Number);
  if (!a.eps || !y || !m || !d) return false;
  const days = Math.floor((now.getTime() - new Date(y, m - 1, d).getTime()) / 86_400_000);
  return days > (a.eps + 1) * 7;
}

/** 从开播日起按每周一集算到今天是第几集；未开播或日期无效时为 null */
export function weeksSince(airDate: string, now = new Date()): number | null {
  const [y, m, d] = airDate.split("-").map(Number);
  if (!y || !m || !d) return null;
  const days = Math.floor((now.getTime() - new Date(y, m - 1, d).getTime()) / 86_400_000);
  return days < 0 ? null : Math.floor(days / 7) + 1;
}

/** 追番后按当前要求缺的集，以及接受哪些降级档位后能补上 */
export interface DowngradeOffer {
  /** 已播出、要追、还没有版本的集数 */
  needed: number;
  missing: number[];
  fillable: number[];
  tiers: string[];
}
