/**
 * 开发专用：在普通浏览器中预览界面时模拟后端命令。
 * 只在 `vite dev` 且不在 Tauri WebView 中时加载，不会进入生产包。
 */
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { Settings } from "@/types/settings";
import type { AnimeSummary, GroupSummary, Release, Subscription } from "@/types/anime";

// 开发预览直接请求 Bangumi 公开 API（允许跨域），只做最小字段映射。
type Raw = Record<string, any>;
const fresh = <T,>(data: T) => ({ data, fetchedAt: Math.floor(Date.now() / 1000), stale: false });
const bgm = (path: string, init?: RequestInit) => fetch(`https://api.bgm.tv${path}`, init).then((r) => r.json() as Promise<Raw>);
const https = (u?: string) => (u ? u.replace(/^http:/, "https:").replace(/^https:\/\/lain\.bgm\.tv\/pic\/cover\/[a-z]\//, "https://lain.bgm.tv/r/400/pic/cover/l/") : null);
function summary(r: Raw): AnimeSummary {
  const date: string | null = r.date ?? r.air_date ?? null;
  return {
    id: r.id,
    name: r.name ?? "",
    nameCn: r.name_cn ?? "",
    cover: https(r.images?.large ?? r.images?.common),
    airDate: date,
    airWeekday: r.air_weekday ?? (date ? ((new Date(date).getDay() + 6) % 7) + 1 : null),
    score: r.rating?.score || null,
    rank: r.rating?.rank || null,
    eps: r.eps || r.total_episodes || null,
    platform: r.platform ?? null,
    popularity: (r.collection?.doing ?? 0) + Math.floor((r.collection?.wish ?? 0) / 4),
  };
}
// 开发预览也接上 bangumi-data（只取放送时刻与完结时刻），与后端的取法一致：近几季的单月文件
type BdItem = { type: string; begin: string; end: string; broadcast?: string; sites: { site: string; id?: string }[] };
let bangumiData: Promise<Map<number, BdItem>> | null = null;
function loadBangumiData(): Promise<Map<number, BdItem>> {
  if (bangumiData) return bangumiData;
  const now = new Date();
  const base = now.getFullYear() * 12 + Math.floor(now.getMonth() / 3) * 3;
  const months = Array.from({ length: 15 }, (_, i) => base - 9 + i).map((m) => `${Math.floor(m / 12)}/${String((m % 12) + 1).padStart(2, "0")}`);
  bangumiData = Promise.all(
    months.map((m) =>
      fetch(`https://cdn.jsdelivr.net/gh/bangumi-data/bangumi-data@master/data/items/${m}.json`)
        .then((r) => (r.ok ? (r.json() as Promise<BdItem[]>) : []))
        .catch(() => [] as BdItem[]),
    ),
  ).then((files) => {
    const map = new Map<number, BdItem>();
    for (const item of files.flat()) {
      const id = Number(item.sites.find((x) => x.site === "bangumi")?.id);
      if (id && (item.type === "tv" || item.type === "web")) map.set(id, item);
    }
    return map;
  });
  return bangumiData;
}
async function annotate<T extends AnimeSummary>(list: T[]): Promise<T[]> {
  const data = await loadBangumiData();
  for (const a of list) {
    const e = data.get(a.id);
    if (!e) continue;
    const [r, start, period] = (e.broadcast ?? "").split("/");
    const weekly = r === "R" && period === "P7D";
    a.airing = { start: Date.parse(weekly ? start! : e.begin) / 1000, weekly, end: e.end ? Date.parse(e.end) / 1000 : null };
  }
  return list;
}

const rel = (id: number, title: string, groupName: string, episode: number, extra: Partial<Release> = {}): Release => ({
  id, title, groupName, episode, resolution: "1080p", subtitle: "zh-Hans+Hant", size: 600 << 20, publishedAt: "2026-11-30T16:00:00Z", status: "available",
  isBatch: false, epTo: null, subFormat: "internal", codec: "hevc", source: "web", version: 1, locked: false, selectReason: null, trusted: true, site: "page.example.invalid", alternateEpisode: null, alternateEpTo: null, episodePending: false, downloadState: null, ...extra,
});
const mockReleases: Release[] = [
  rel(5, "[ANi] 示例番 [13][1080p]", "ANi", 13, { alternateEpisode: 1, episodePending: true }),
  rel(1, "[LoliHouse] 示例番 - 08 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]", "LoliHouse", 8, { status: "selected", selectReason: "口碑字幕组 · 简繁内封 · 1080p" }),
  rel(2, "[ANi] 示例番 - 08 [1080P][Baha][WEB-DL][AAC AVC][CHT][MP4]", "ANi", 8, { subtitle: "zh-Hant", subFormat: "embedded", codec: "avc", site: "search.example.invalid" }),
  rel(3, "【喵萌奶茶屋】★10月新番★[示例番][07v2][1080p][简日双语]", "喵萌奶茶屋", 7, { status: "selected", locked: true, selectReason: "手动选择", downloadState: "downloaded", subtitle: "zh-Hans", subFormat: "embedded", codec: "avc", version: 2 }),
  rel(4, "[LoliHouse] 示例番 [01-06][WebRip 1080p HEVC-10bit AAC][简繁内封字幕][Fin]", "LoliHouse", 1, { isBatch: true, epTo: 6, size: 3600 * 2 ** 20 }),
];
const subs = new Map<number, Subscription>();
/** 追番前的草稿：两秒半后「搜索完成」 */
const drafts = new Map<number, { animeId: number; readyAt: number }>();
const v = (key: string, episodes: number[], hasBatch = false) => {
  const [resolution, subtitle, subFormat] = key.split("|");
  return { key, resolution: resolution || null, subtitle: subtitle || null, subFormat: (subFormat || null) as Release["subFormat"], episodes, latestEpisode: episodes.at(-1) ?? null, hasBatch, releaseCount: episodes.length };
};
const range = (a: number, b: number) => Array.from({ length: b - a + 1 }, (_, i) => a + i);
const mockGroups: GroupSummary[] = [
  { name: "ANi", tier: "b", latestEpisode: 9, lastPublishedAt: "2026-12-03T05:56:00Z", resolutions: ["1080p"], subtitles: ["zh-Hant"], releaseCount: 9, versions: [v("1080p|zh-Hant|embedded", range(1, 9))] },
  { name: "喵萌奶茶屋", tier: "a", latestEpisode: 8, lastPublishedAt: "2026-11-30T14:45:00Z", resolutions: ["1080p", "720p"], subtitles: ["zh-Hans", "zh-Hant"], releaseCount: 22, versions: [v("1080p|zh-Hans|internal", range(1, 8)), v("1080p|zh-Hant|internal", range(1, 8)), v("720p|zh-Hans|embedded", [1, 2, 3, 5, 6])] },
  { name: "LoliHouse", tier: "a", latestEpisode: 8, lastPublishedAt: "2026-11-30T16:00:00Z", resolutions: ["1080p"], subtitles: ["zh-Hans+Hant"], releaseCount: 9, versions: [v("1080p|zh-Hans+Hant|internal", range(1, 8), true)] },
];
let nextSubId = 1;
const onlineProgress = new Map<string, { position: number; duration: number | null; finished: boolean; updatedAt: string }>();

const defaults: Settings = {
  general: { language: "zh-CN", theme: "system", launchAtLogin: false, minimizeToTray: true, watchMode: "library" },
  storage: { downloadDir: "C:\\Users\\Demo\\Videos\\AniNest\\Downloads", libraryDir: "C:\\Users\\Demo\\Videos\\AniNest\\Anime", organizeMode: "hardlinkFirst", dirsConfirmed: true },
  download: { maxDownloadKib: 0, maxUploadKib: 0, maxActiveDownloads: 3, seedAfterComplete: true, seedRatioLimit: 0, seedTimeLimitMinutes: 0, deleteAfterSeeding: false, listenPort: 6881, skipUnneededFiles: true },
  subscription: { preferredResolution: "1080p", subtitleLanguage: "zh-Hans", refreshIntervalMinutes: 30, source: "all", sites: [
    { id: "page.example.invalid", name: "示例番剧页站", kind: "bangumiPage", url: "https://page.example.invalid", originalName: false, enabled: true },
    { id: "search.example.invalid", name: "示例搜索站", kind: "search", url: "https://search.example.invalid/rss.xml?keyword={keyword}", originalName: false, enabled: true },
  ], waitMinutes: 60, allowUnknownSubtitle: false, resolutionFallback: [], subtitleFallback: [], switchWindowMinutes: 10, switchMinProgress: 20, speedSelection: true, autoUpgrade: true, excludeWords: "", selectionMode: "auto" },
  player: { autoPlayNext: true, resumePlayback: true, hardwareDecoding: true, autoSkip: false, interpolation: false, interpolationHeight: "720", interpolationEnhance: true, upscale: false, upscaleSharpness: "medium" },
  network: { proxyUrl: "", bangumiMirror: "off", bangumiApiUrl: "", bangumiImageUrl: "", bangumiWeb: false },
  diagnostics: { logLevel: "info" },
  notification: {
    events: { libraryAdded: true, downloadFailed: true, diskLow: true, episodeMissing: true, updateAvailable: true },
    system: { enabled: true },
    telegram: { enabled: false, botToken: "", chatId: "", apiUrl: "" },
    bark: { enabled: false, serverUrl: "https://api.day.app", deviceKey: "" },
  },
};

let guideDone = false;
let cloudAccount: { email: string; displayName: string } | null = null;
/** 同步状态：邮箱以 other 开头时模拟「这台设备之前是另一个账号」，以 nosync 开头时模拟同步失败 */
let cloudSync = { enabled: true, adopted: false, at: Date.now() - 90_000 };
const syncStatus = () =>
  cloudAccount && {
    enabled: cloudSync.enabled,
    syncing: false,
    lastSyncedAt: cloudSync.at,
    error: cloudAccount.email.startsWith("nosync") ? { code: "network", key: "cloudUnreachable", message: "cloudUnreachable", field: null } : null,
    previousAccount: cloudAccount.email.startsWith("other") && !cloudSync.adopted ? "before@example.com" : null,
  };
/** 待确认下载：网址带 ?held 时给出一组示例 */
let heldItems = [
  { id: 901, animeId: 400602, name: "葬送的芙莉莲", episodes: 28, unwatched: 16, needsRange: false, customFeed: false },
  { id: 902, animeId: 975, name: "海贼王", episodes: 1100, unwatched: 1100, needsRange: true, customFeed: false },
  { id: 903, animeId: 425998, name: "一部名字特别特别长、长到一行根本放不下、必须截断才不会把旁边挤变形的番剧", episodes: 12, unwatched: 12, needsRange: false, customFeed: true },
  { id: 904, animeId: 1, name: "刚开播的番", episodes: 0, unwatched: 0, needsRange: false, customFeed: false },
  { id: 905, animeId: 2, name: "没有放送资料的番", episodes: null, unwatched: null, needsRange: false, customFeed: false },
].map((x) => ({ ...x, cover: null, episodeSize: 700 * 2 ** 20 }));
const cloudError = (key: string): never => {
  throw { code: "validation", key, message: key, field: null };
};
const later = <T,>(run: () => T) => new Promise((r) => setTimeout(r, 400)).then(run);

export function installMockIpc() {
  let settings: Settings = structuredClone(defaults);
  mockWindows("main");
  mockIPC((ipcCmd, ipcArgs) => {
    // 桌面版所有命令都经由 `api` 转发
    const { cmd, args } = (ipcCmd === "api" ? ipcArgs : { cmd: ipcCmd, args: ipcArgs }) as { cmd: string; args: Record<string, unknown> };
    // 追番时选的下载范围：只模拟起始集与结束集之后的一段跳过（总集数按 999 算）
    const mockRange = (range?: { start: number; end: number | null } | null): Partial<Subscription> =>
      range ? { startEpisode: range.start > 1 ? range.start : null, skippedEpisodes: range.end ? `${range.end + 1}-999` : "" } : {};
    const createSub = (animeId: number, extra: Partial<Subscription> = {}) =>
      bgm(`/v0/subjects/${animeId}`).then((s) => {
          const sub: Subscription = {
            id: nextSubId++, animeId, status: "active", feedUrl: null, customFeedUrl: null, keyword: s.name_cn || s.name,
            groupName: null, resolution: null, subtitle: null, includeWords: "", excludeWords: "", createdAt: new Date().toISOString(),
            lastCheckedAt: null, lastError: null, lastNotice: null, episodeOffset: null, autoOffset: 0, offsetSource: "chain", anime: summary(s), releaseCount: 0, selectedEpisodes: [],
            startEpisode: null, skippedEpisodes: "", includeAny: false, archivedAt: null, pinnedVersion: null, acceptedDowngrade: "", downloadedEpisodes: [], watchedCount: 0, airedEpisodes: null, missingEpisodes: [],
          };
          Object.assign(sub, extra);
          subs.set(sub.id, sub);
          return sub;
        });
    switch (cmd) {
      case "get_watch_status": {
        const mode = settings.general.watchMode ?? "library";
        return { watchMode: mode, gate: mode === "online" ? "online" : "open", autoDownload: mode === "library", storage: { ready: true, issues: [] }, onlineSupported: true, sites: settings.subscription.sites.length, enabledSites: settings.subscription.sites.filter((x) => x.enabled).length };
      }
      case "get_settings":
        return settings;
      case "update_settings": {
        const patch = (args as { patch: Record<string, object> }).patch;
        const next = structuredClone(settings) as unknown as Record<string, object>;
        for (const [k, v] of Object.entries(patch)) next[k] = { ...next[k], ...v };
        const n = next as unknown as Settings;
        const r = n.subscription.refreshIntervalMinutes;
        if (r < 10 || r > 1440) throw { code: "validation", field: "subscription.refreshIntervalMinutes", message: "刷新间隔需在 10 到 1440 分钟之间" };
        if (n.network.proxyUrl && !/^(https?|socks5h?):\/\/[^/]+/.test(n.network.proxyUrl))
          throw { code: "validation", field: "network.proxyUrl", message: "代理地址格式无效，例如 http://127.0.0.1:7890" };
        settings = n;
        return settings;
      }
      case "cloud_status":
        // 网址带 ?guide 时模拟还没看过登录引导
        return { available: true, account: cloudAccount, loginGuide: !cloudAccount && !guideDone && new URLSearchParams(location.search).has("guide") };
      case "finish_login_guide":
        guideDone = true;
        return null;
      case "cloud_send_code": {
        // 假流程：不联网、不发信。邮箱名里带 limit / down 时模拟限流与连不上，验证码固定为 123456
        const email = String(args.email);
        const failure = email.startsWith("limit") ? "cloudRateLimited" : email.startsWith("down") ? "cloudUnreachable" : email.startsWith("mail") ? "cloudMailUnavailable" : null;
        return later(() => (failure ? cloudError(failure) : null));
      }
      case "cloud_login":
        return later(() => (args.password === "password1" ? (cloudAccount = { email: String(args.email), displayName: "番栖" }) : cloudError("cloudInvalidCredentials")));
      case "cloud_register":
      case "cloud_reset_password":
        return later(() => {
          if (args.code !== "123456") return cloudError("cloudInvalidCode");
          if (String(args.email).startsWith("taken")) return cloudError("cloudEmailTaken");
          return (cloudAccount = { email: String(args.email), displayName: String(args.displayName ?? cloudAccount?.displayName ?? "番栖") });
        });
      case "cloud_logout":
        cloudAccount = null;
        return null;
      case "cloud_sync_status":
        return syncStatus();
      case "cloud_sync_now":
        cloudSync.at = Date.now();
        return later(syncStatus);
      case "set_cloud_sync":
        cloudSync.enabled = Boolean(args.enabled);
        return later(syncStatus);
      case "cloud_sync_adopt":
        cloudSync.adopted = true;
        return later(syncStatus);
      case "get_held_downloads": {
        const demo = new URLSearchParams(location.search).get("held");
        return { items: demo == null ? [] : heldItems, storageReady: demo !== "nostorage", downloadFree: (demo === "short" ? 9 : 420) * 2 ** 30, libraryFree: demo === "two" ? 1800 * 2 ** 30 : null, doubled: demo === "copy" };
      }
      case "start_held_downloads":
        heldItems = heldItems.filter((x) => !(args.ids as number[]).includes(x.id));
        return later(() => null);
      case "test_notification":
        return null;
      case "detect_site": {
        const input = String((args as { input: string }).input);
        const host = input.replace(/^\w+:\/\//, "").split(/[/?#]/)[0] ?? "";
        if (!host.includes(".")) throw { code: "validation", field: "site", message: "请输入资源站的链接，例如 https://站点域名/" };
        return { site: { id: host, name: host.replace(/^www\./, ""), kind: "search", url: `https://${host}/rss.xml?keyword={keyword}`, originalName: false, enabled: true }, items: 12, keyword: "芙莉莲" };
      }
      case "reset_settings":
        settings = structuredClone(defaults);
        return settings;
      case "get_app_info":
        return { name: "AniNest", version: "0.1.0-dev", platform: "browser", mode: "desktop", dataDir: "(mock)", logDir: "(mock)", onboarding: false };
      case "get_list_progress":
        return null;
      case "get_calendar":
        return bgm("/calendar").then(async (days) =>
          fresh(
            await Promise.all(
              (days as unknown as Raw[]).map(async (d) => ({ weekday: d.weekday.id, items: await annotate((d.items as Raw[]).map(summary).sort((a, b) => b.popularity - a.popularity)) })),
            ),
          ),
        );
      case "get_season": {
        const { year, season } = args as { year: number; season: number };
        return bgm(`/v0/subjects?type=2&cat=1&year=${year}&month=${season * 3 - 2}&sort=date&limit=50`).then(async (p) =>
          fresh(await annotate((p.data as Raw[]).map(summary).sort((a, b) => b.popularity - a.popularity))),
        );
      }
      case "search_anime": {
        const { keyword, offset } = args as { keyword: string; offset: number };
        return bgm(`/v0/search/subjects?limit=30&offset=${offset}`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ keyword, filter: { type: [2] } }),
        }).then((p) => { const items = (p.data as Raw[]).map(summary); const next = p.offset + p.data.length; return { items, total: p.total, offset: p.offset, nextOffset: next < p.total && p.data.length > 0 ? next : null }; });
      }
      case "get_anime": {
        const { id } = args as { id: number };
        return Promise.all([bgm(`/v0/subjects/${id}`), bgm(`/v0/episodes?subject_id=${id}&type=0&limit=200`)]).then(async ([s, e]) => ({
          ...(await annotate([summary(s)]))[0]!,
          summary: String(s.summary ?? "").replace(/\r\n/g, "\n").replace(/\n{3,}/g, "\n\n").trim(),
          tags: ((s.tags ?? []) as Raw[]).slice(0, 12).map((t) => t.name),
          episodes: ((e.data ?? []) as Raw[]).map((x) => ({ id: x.id, sort: x.sort, ep: x.ep, name: x.name, nameCn: x.name_cn, airdate: x.airdate, duration: x.duration })),
          subscription: [...subs.values()].find((x) => x.animeId === id) ?? null,
        }));
      }
      case "list_subscriptions":
        return [...subs.values()];
      case "subscribe": {
        const { animeId, range } = args as { animeId: number; range?: { start: number; end: number | null } | null };
        return createSub(animeId, { ...mockRange(range), rangeConfirmed: settings.general.watchMode !== "online" || !!range });
      }
      case "unsubscribe":
        subs.delete((args as { id: number }).id);
        return null;
      case "export_subscriptions":
        return { format: "aninest-subscriptions", version: 1, exportedAt: new Date().toISOString(), subscriptions: [...subs.values()].map((s) => ({ animeId: s.animeId, name: s.keyword })) };
      case "import_subscriptions":
        return { added: 0, skipped: (args as { data: { subscriptions?: unknown[] } }).data.subscriptions?.length ?? 0, failed: [] };
      case "update_subscription": {
        const { id, patch } = args as { id: number; patch: Partial<Subscription> & { archived?: boolean; confirmRange?: boolean } };
        const { archived, confirmRange, ...rest } = patch;
        const next = { ...subs.get(id)!, ...rest };
        if (confirmRange !== undefined || rest.startEpisode !== undefined || rest.skippedEpisodes !== undefined) next.rangeConfirmed = confirmRange ?? true;
        if (archived !== undefined) Object.assign(next, { archivedAt: archived ? new Date().toISOString() : null, status: archived ? "paused" : "active" });
        subs.set(id, next);
        return next;
      }
      case "list_releases":
        return mockReleases;
      case "list_release_groups":
        return mockGroups;
      case "prepare_subscribe": {
        const { animeId } = args as { animeId: number };
        const existing = [...subs.values()].find((x) => x.animeId === animeId);
        if (existing) return { draftId: existing.id, followed: true };
        const draftId = nextSubId++;
        drafts.set(draftId, { animeId, readyAt: Date.now() + 2500 });
        return { draftId, followed: false };
      }
      case "draft_status": {
        const d = drafts.get((args as { draftId: number }).draftId);
        if (!d) throw { code: "notFound", message: "草稿不存在", field: null };
        const checked = Date.now() >= d.readyAt;
        return { checked, error: null, notice: null, groups: checked ? mockGroups : [] };
      }
      case "downgrade_offer": {
        const sub = subs.get((args as { id: number }).id);
        return sub && !sub.acceptedDowngrade ? { needed: 4, missing: [2, 3, 4], fillable: [2, 3], tiers: ["unknown"] } : null;
      }
      case "accept_downgrade": {
        const { id, tiers } = args as { id: number; tiers: string[] };
        const next = { ...subs.get(id)!, acceptedDowngrade: tiers.join(",") };
        subs.set(id, next);
        return next;
      }
      case "cancel_subscribe":
        drafts.delete((args as { draftId: number }).draftId);
        return null;
      case "confirm_subscribe": {
        const { draftId, group, version, range } = args as { draftId: number; group: string | null; version: string | null; range?: { start: number; end: number | null } | null };
        const d = drafts.get(draftId);
        if (!d) throw { code: "notFound", message: "草稿不存在", field: null };
        drafts.delete(draftId);
        return createSub(d.animeId, { groupName: group, pinnedVersion: group ? version : null, ...mockRange(range) });
      }
      case "switch_group": {
        const { id, group, version } = args as { id: number; group: string | null; version: string | null };
        const next = { ...subs.get(id)!, groupName: group, pinnedVersion: group ? version : null, resolution: null, subtitle: null };
        subs.set(id, next);
        return next;
      }
      case "choose_release": {
        // 与后端一致：选中并锁定，同集其他已选版本改为忽略
        const { releaseId, episode } = args as { releaseId: number; episode: number | null };
        const chosen = mockReleases.find((r) => r.id === releaseId);
        if (!chosen) throw { code: "notFound", message: "资源不存在", field: null };
        if (chosen.episodePending) {
          if (episode == null || (episode !== chosen.episode && episode !== chosen.alternateEpisode)) {
            throw { code: "validation", message: "请确认该资源的本季集号", field: "release" };
          }
          if (episode === chosen.alternateEpisode) chosen.epTo = chosen.alternateEpTo;
          Object.assign(chosen, { episode, alternateEpisode: null, alternateEpTo: null, episodePending: false });
        }
        for (const r of mockReleases) {
          if (r.id !== releaseId && r.status === "selected" && r.episode === chosen.episode) Object.assign(r, { status: "ignored", locked: false });
        }
        Object.assign(chosen, { status: "selected", locked: true, selectReason: "手动选择" });
        return null;
      }
      case "refresh_subscription":
        return { newReleases: 0, selected: 0 };
      case "get_downloads":
        return { engine: { state: "unavailable", reason: "当前构建未包含下载内核" }, tasks: [], downloadSpeed: 0, uploadSpeed: 0, freeSpace: 214_748_364_800, network: null };
      case "list_library":
      case "list_library_files":
        return [];
      case "get_skip_times":
        return { op: null, ed: null };
      case "get_enhance_status":
      case "install_enhance_runtime":
      case "remove_enhance_runtime":
        return { state: "missing", download: 79_745_652, disk: 182_349_824 };
      case "get_player_state":
        return { available: false, playingMediaId: null };
      case "quit_app":
        return null;
      case "pick_directory":
      case "open_location":
        return null;
      // 浏览器预览里没有真实效果的操作：明确列出，视为成功
      case "pause_download":
      case "resume_download":
      case "retry_download":
      case "keep_download_source":
      case "reset_download_episode":
      case "remove_download":
      case "refresh_all_subscriptions":
      case "delete_media_file":
      case "stop_player":
        return null;
      case "scan_library":
      case "import_folder":
        return { added: 0, missing: 0, matched: 0, unmatched: 0, followed: 0 };
      case "save_playback":
        return null;
      case "list_dirs":
        return { path: "/data", parent: "/", dirs: ["Anime", "Downloads"] };
      // 在线追番：播放目录取 Bangumi 剧集，候选资源给两条示例；在线会话停在取元数据阶段
      case "get_play_catalog": {
        const { animeId } = args as { animeId: number };
        const today = new Date(Date.now() + 9 * 3600_000).toISOString().slice(0, 10);
        return bgm(`/v0/episodes?subject_id=${animeId}&type=0&limit=200`).then((e) => {
          const episodes = ((e.data ?? []) as Raw[]).map((x) => {
            const n = Number(x.ep ?? x.sort);
            const p = onlineProgress.get(`${animeId}/ep:${n}`) ?? null;
            return { key: `ep:${n}`, kind: "ep", number: n, bgmEpisodeId: x.id, title: x.name_cn || x.name || "", airdate: x.airdate || null, aired: !x.airdate || x.airdate <= today, localMediaId: null, localVersions: 0, progress: p };
          });
          const resume = episodes.find((x) => x.progress && !x.progress.finished) ?? episodes.find((x) => x.aired && !x.progress?.finished);
          return { animeId, episodes, chaptersOk: true, needsLookup: false, resumeKey: resume?.key ?? null, subscribed: [...subs.values()].some((x) => x.animeId === animeId) };
        });
      }
      case "get_episode_target": {
        if ((settings.general.watchMode ?? "library") !== "online") return { kind: "libraryOnly" };
        const { episodeKey } = args as { episodeKey: string };
        const n = Number(episodeKey.split(":")[1]);
        const base = { title: "", group: null, episode: n, epTo: null, isBatch: false, resolution: "1080p", subtitle: "简日双语", subFormat: "内嵌", codec: "HEVC", source: "WebRip", version: 1, publishedAt: new Date().toISOString(), size: 600 << 20, site: "mikan", alsoOn: [], trusted: true, matchState: "single", recommended: false, hasHash: true };
        return {
          kind: "candidates",
          status: "partial",
          fetchedAt: Math.floor(Date.now() / 1000),
          pending: false,
          sources: [{ site: "mikan", name: "蜜柑计划", ok: true, pending: false, items: 40 }, { site: "dmhy", name: "动漫花园", ok: false, pending: false, items: 0 }],
          candidates: [
            { ...base, id: `c${n}a`, title: `[示例字幕组] 示例番剧 - ${String(n).padStart(2, "0")} [1080p][简日双语].mp4`, group: "示例字幕组", recommended: true, codec: "AVC" },
            { ...base, id: `c${n}b`, title: `[另一字幕组] 示例番剧 [01-12 合集][1080p]`, group: "另一字幕组", isBatch: true, episode: 1, epTo: 12, matchState: "batch", size: 7 << 30, site: "dmhy", alsoOn: ["mikan"] },
          ],
        };
      }
      case "create_stream": {
        const { animeId, episodeKey } = args as { animeId: number; episodeKey: string };
        return { kind: "stream", lease: { hostTimeUs: Date.now() * 1000, playbackId: "0123456789abcdef01234567", token: "00", phase: "metadata", reason: null, message: null, animeId, episodeKey, title: "示例资源", file: null, options: [], bufferedAhead: 0, verifiedBytes: 0, downloadRate: 0, peers: 0, seeds: 0, subtitles: [] } };
      }
      case "stream_heartbeat":
        throw { code: "conflict", key: "streamExpired", message: "浏览器预览不能在线播放", field: null };
      case "save_episode_progress": {
        const a = args as { animeId: number; episodeKey: string; position: number; duration: number | null; finished: boolean };
        onlineProgress.set(`${a.animeId}/${a.episodeKey}`, { position: a.position, duration: a.duration, finished: a.finished, updatedAt: new Date().toISOString() });
        return true;
      }
      case "set_episode_watched":
      case "release_stream":
      case "confirm_stream_file":
        return null;
      case "play_media":
        throw { code: "platform", message: "浏览器预览不能播放", field: null };
      default:
        // Tauri 插件（事件监听、窗口控制等）照常放行
        if (cmd.startsWith("plugin:")) return null;
        // 未模拟的命令明确报错，避免把「没实现」误当成功
        throw { code: "platform", message: `浏览器预览未模拟命令：${cmd}`, field: null };
    }
  });
}
