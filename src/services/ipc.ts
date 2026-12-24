import { invoke } from "@tauri-apps/api/core";
import i18n from "@/i18n";
import { isDesktopRemote, isTauri } from "@/services/runtime";
import type {
  AppError,
  AppInfo,
  AuthStatus,
  BootstrapConfig,
  ClientPrefs,
  ImportReport as DataImportReport,
  Location,
  ModeSwitchReadiness,
  NetworkProbe,
  ReleaseNotes,
  RemoteConnectionTest,
  RemoteProfile,
  RunMode,
  RuntimeContext,
  UpdateInfo,
  WatchStatus,
} from "@/types/app";
import type { DetectedSite, NotificationChannel, Settings, SettingsPatch } from "@/types/settings";
import type { DirListing, DownloadOverview, LibraryEntry, MediaAudio, MediaFile, ScanReport, SkipTimes, SubtitleFonts, SubtitleTrack } from "@/types/library";
import type { LeaseView, PlayCatalog, PlayTarget, ProbeSnapshot, StreamStart } from "@/types/online";
import type { CloudSyncStatus, HeldDownloads } from "@/types/cloud";
import type { CloudAccount, CloudStatus, DanmakuList } from "@/types/danmaku";
import type { DanmakuComment } from "@/features/danmaku/danmaku-layout";
import type { AnimeDetail, AnimeSummary, Cached, CalendarDay, DowngradeOffer, DraftStatus, EpisodeRange, FetchMode, FetchStatus, ListProgress, GroupSummary, ImportReport, Page, RefreshOutcome, Release, Subscription, SubscriptionPatch } from "@/types/anime";

export const REPO_URL = "https://github.com/1010323691/AniNest";

const fetchArgs = (mode: FetchMode) => ({ refresh: mode !== "cached", force: mode === "force" });

/** 列表获取进度的键，与后端一致 */
export const progressKeys = {
  calendar: "calendar",
  season: (year: number, season: number) => `season:${year}-${season}`,
};

export function isAppError(value: unknown): value is AppError {
  if (typeof value !== "object" || value === null) return false;
  const v = value as Record<string, unknown>;
  return typeof v.code === "string" && typeof v.message === "string" && (v.field === undefined || v.field === null || typeof v.field === "string");
}

/** 后端错误带翻译键时，按当前界面语言替换文案（没有对应翻译则保留后端的中文原文） */
export function localizeError(err: AppError): AppError {
  if (!err.key) return err;
  // 键来自后端，运行时才知道：不走类型化的键检查
  const k = `errors.${err.key}` as never;
  return i18n.exists(k) ? { ...err, message: String(i18n.t(k, err.params ?? {})) } : err;
}

export function toAppError(err: unknown): AppError {
  if (isAppError(err)) return localizeError(err);
  const message = err instanceof Error ? err.message : String(err);
  return { code: "unknown", message, field: null };
}

/** 网页版会话失效（或尚未设置密码）时广播，访问控制页据此切回登录 */
export const UNAUTHORIZED_EVENT = "aninest:unauthorized";

async function post<T>(url: string, body: unknown, keepalive = false, signal?: AbortSignal): Promise<T> {
  const res = await fetch(url, {
    method: "POST",
    keepalive,
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body ?? {}),
    signal,
  });
  const data: unknown = await res.json().catch(() => null);
  if (!res.ok) {
    if (res.status === 401 && !url.startsWith("/api/auth/")) window.dispatchEvent(new Event(UNAUTHORIZED_EVENT));
    throw isAppError(data) ? data : { code: "network", message: `HTTP ${res.status}`, field: null };
  }
  return data as T;
}

/** 桌面版经 Tauri IPC、网页版经 HTTP 调用同一套后端命令；`signal` 只对 HTTP 有效 */
async function call<T>(cmd: string, args?: Record<string, unknown>, signal?: AbortSignal): Promise<T> {
  try {
    if (isTauri) return await invoke<T>("api", { cmd, args: args ?? {} });
    return await post<T>(`/api/invoke/${cmd}`, args ?? {}, ["release_stream", "cancel_source_probe", "report_stream_quality"].includes(cmd), signal);
  } catch (err) {
    throw toAppError(err);
  }
}

/** 网页版或桌面远程模式的访问控制（会话 Cookie） */
export const auth = {
  status: async (): Promise<AuthStatus> => {
    if (isDesktopRemote()) return call<AuthStatus>("remote_auth_status");
    const res = await fetch("/api/auth/status");
    if (!res.ok) throw toAppError({ code: "network", message: `HTTP ${res.status}`, field: null });
    return (await res.json()) as AuthStatus;
  },
  setup: (password: string) =>
    isDesktopRemote()
      ? call<void>("remote_auth_setup", { password })
      : post<void>("/api/auth/setup", { password }).catch((e: unknown) => Promise.reject(toAppError(e))),
  login: (password: string) =>
    isDesktopRemote()
      ? call<void>("remote_auth_login", { password })
      : post<void>("/api/auth/login", { password }).catch((e: unknown) => Promise.reject(toAppError(e))),
  logout: () =>
    isDesktopRemote()
      ? call<void>("remote_auth_logout")
      : post<void>("/api/auth/logout", {}).catch((e: unknown) => Promise.reject(toAppError(e))),
  changePassword: (current: string, password: string) =>
    isDesktopRemote()
      ? call<void>("remote_auth_change_password", { current, password })
      : post<void>("/api/auth/password", { current, password }).catch((e: unknown) => Promise.reject(toAppError(e))),
};

/** 所有 IPC 调用集中于此，前端不直接访问系统能力。 */
export const ipc = {
  /** 桌面端运行模式、连接配置与客户端共享偏好 */
  getRuntimeContext: () => call<RuntimeContext>("get_runtime_context"),
  getBootstrapConfig: () => call<BootstrapConfig>("get_bootstrap_config"),
  saveClientPrefs: (prefs: Partial<ClientPrefs>) => call<ClientPrefs>("save_client_prefs", { prefs }),
  saveRemoteProfile: (params: { id?: string | null; name: string; url: string; setActive?: boolean }) =>
    call<RemoteProfile>("save_remote_profile", params),
  deleteRemoteProfile: (id: string) => call<void>("delete_remote_profile", { id }),
  selectRemoteProfile: (id: string) => call<RemoteProfile>("select_remote_profile", { id }),
  testRemoteConnection: (url: string, profileId?: string | null) =>
    call<RemoteConnectionTest>("test_remote_connection", { url, profileId: profileId ?? null }),
  checkModeSwitchReadiness: () => call<ModeSwitchReadiness>("check_mode_switch_readiness"),
  switchRunMode: (targetMode: RunMode, profileId?: string | null) =>
    call<void>("switch_run_mode", { targetMode, profileId: profileId ?? null }),
  remoteReconnect: () => call<RemoteConnectionTest>("remote_reconnect"),
  /** 远程客户端模式下独立检查/触发 Docker 服务端更新（与桌面客户端自身更新分离） */
  remoteCheckServerUpdate: () => call<UpdateInfo | null>("remote_check_server_update"),
  remoteInstallServerUpdate: () => call<void>("remote_install_server_update"),
  remoteServerInstallStatus: () => call<AppError | null>("remote_server_install_status").then((e) => (e ? toAppError(e) : null)),

  getAppInfo: () => call<AppInfo>("get_app_info"),
  /** 上次运行的版本（不含）到当前版本（含）的 Release 更新说明，新版本在前 */
  getReleaseNotes: (since: string | null) => call<ReleaseNotes[]>("get_release_notes", { since }),
  quitApp: () => call<void>("quit_app"),
  openLocation: (location: Location) => call<void>("open_location", { location }),
  /** 打开项目 GitHub 主页：桌面版交给系统浏览器，网页版新开标签页 */
  openRepo: async () => {
    if (isTauri) return call<void>("open_repo");
    window.open(REPO_URL, "_blank", "noopener,noreferrer");
  },
  /** 检查新版本：桌面版读安装包更新源，网页版（Docker）另外确认镜像已发布 */
  checkUpdate: () => call<UpdateInfo | null>("check_update"),
  /** 桌面版：下载并安装上次检查到的新版本，成功后应用自动重启；网页版：让更新器拉取新镜像并重建容器 */
  installUpdate: () => call<void>("install_update"),
  /** 网页版：上一次「立即更新」后来失败的原因，进行中或无错误时为 null */
  installStatus: () => call<AppError | null>("install_status").then((e) => (e ? toAppError(e) : null)),
  /** 网页版选择目录：列出服务器上的子目录 */
  listDirs: (path?: string) => call<DirListing>("list_dirs", { path: path ?? null }),
  pickDirectory: (title: string, initial?: string) =>
    call<string | null>("pick_directory", { title, initial: initial ?? null }),
  getSettings: () => call<Settings>("get_settings"),
  getWatchStatus: () => call<WatchStatus>("get_watch_status"),
  /** 只提交改动的字段，后端合并，避免并发保存互相覆盖 */
  updateSettings: (patch: SettingsPatch) => call<Settings>("update_settings", { patch }),
  resetSettings: () => call<Settings>("reset_settings"),
  /** 导出设置、订阅与观看进度（JSON 对象） */
  exportData: () => call<unknown>("export_data"),
  importData: (data: unknown) => call<DataImportReport>("import_data", { data }),
  /** 诊断信息（脱敏的纯文本） */
  getDiagnostics: () => call<string>("get_diagnostics"),
  /** 桌面版：弹出「另存为」保存导出数据或诊断信息，返回保存路径，取消时为 null */
  saveExport: (kind: "data" | "diagnostics", title: string, fileName: string) => call<string | null>("save_export", { kind, title, fileName }),
  /** 桌面版：选择导出文件并导入，取消时为 null */
  openImport: (title: string) => call<DataImportReport | null>("open_import", { title }),
  testNetwork: () => call<NetworkProbe[]>("test_network"),
  completeOnboarding: () => call<void>("complete_onboarding"),
  /** 网页版：外部播放器用的签名链接（相对路径，7 天有效） */
  mediaLink: (id: number) => call<string>("media_link", { id }),
  detectSite: (input: string) => call<DetectedSite>("detect_site", { input }),
  /** 用已保存的设置向指定渠道发一条测试通知，失败时抛出原因 */
  testNotification: (channel: NotificationChannel) => call<void>("test_notification", { channel }),

  getCalendar: (mode: FetchMode = "cached") => call<Cached<CalendarDay[]>>("get_calendar", fetchArgs(mode)),
  getSeason: (year: number, season: number, mode: FetchMode = "cached") => call<Cached<AnimeSummary[]>>("get_season", { year, season, ...fetchArgs(mode) }),
  /** 头图横幅（AniList）：available 为假表示连不上；banners 键为番剧 ID，没有横幅的不返回 */
  getBanners: (anime: { id: number; airDate: string | null }[]) => call<{ available: boolean; banners: Record<string, string> }>("get_banners", { anime }),
  getListProgress: (key: string) => call<ListProgress | null>("get_list_progress", { key }),
  /** 数据源状态（只读本机记录，不发请求） */
  getSourceStatus: () => call<{ officialUnreachable: boolean }>("get_source_status"),
  /** 试连一次官方 Bangumi 并更新连通状态 */
  probeSource: () => call<{ officialUnreachable: boolean }>("probe_source"),
  searchAnime: (keyword: string, offset = 0) => call<Page<AnimeSummary>>("search_anime", { keyword, offset }),
  /** cacheFirst：先用本地资料（不论新旧），都没有才联网；为 false 时先更新过期的资料。界面用 `useAnimeDetail` */
  getAnime: (id: number, cacheFirst: boolean, signal?: AbortSignal) => call<AnimeDetail>("get_anime", { id, cacheFirst }, signal),

  /** 这部番的资料访问到哪一步、上次为什么失败（只读本机记录，不发请求） */
  getAnimeFetchStatus: (id: number) => call<FetchStatus | null>("get_anime_fetch_status", { id }),
  /** 忘掉这部番刚失败过的记录，随后的更新会重新请求 */
  retryAnimeFetch: (id: number) => call<void>("retry_anime_fetch", { id }),

  listSubscriptions: () => call<Subscription[]>("list_subscriptions"),
  subscribe: (animeId: number, range: EpisodeRange | null = null) => call<Subscription>("subscribe", { animeId, range }),
  /** 指定字幕组模式：先建草稿并后台搜索资源，确认后才算追番 */
  prepareSubscribe: (animeId: number) => call<{ draftId: number; followed: boolean }>("prepare_subscribe", { animeId }),
  draftStatus: (draftId: number) => call<DraftStatus>("draft_status", { draftId }),
  /** group 为 null 表示按自动选种追番 */
  confirmSubscribe: (draftId: number, group: string | null, version: string | null, range: EpisodeRange | null = null) => call<Subscription>("confirm_subscribe", { draftId, group, version, range }),
  cancelSubscribe: (draftId: number) => call<void>("cancel_subscribe", { draftId }),
  /** 首次搜索完后，按当前要求缺的集里接受降级能补上的；没有时为 null */
  downgradeOffer: (id: number) => call<DowngradeOffer | null>("downgrade_offer", { id }),
  acceptDowngrade: (id: number, tiers: string[]) => call<Subscription>("accept_downgrade", { id, tiers }),
  /** 中途换字幕组：已下载完成的集保留，其余集按新字幕组重新选；group 为 null 回到自动选种 */
  switchGroup: (id: number, group: string | null, version: string | null) => call<Subscription>("switch_group", { id, group, version }),
  /** 取消追番（资源库模式默认同时删除下载与媒体库文件；在线模式可选 deleteLibrary） */
  unsubscribe: (id: number, expectedMode: "online" | "library", deleteLibrary?: boolean) =>
    call<void>("unsubscribe", { id, expectedMode, ...(deleteLibrary != null ? { deleteLibrary } : {}) }),
  exportSubscriptions: () => call<unknown>("export_subscriptions"),
  /** 保存文本文件：桌面版弹出「另存为」（取消时返回 false），网页版交给浏览器下载 */
  saveTextFile: async (title: string, fileName: string, contents: string): Promise<boolean> => {
    if (isTauri) return (await call<string | null>("save_text_file", { title, fileName, contents })) != null;
    const url = URL.createObjectURL(new Blob([contents], { type: "application/json" }));
    const a = Object.assign(document.createElement("a"), { href: url, download: fileName });
    a.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
    return true;
  },
  importSubscriptions: (data: unknown) => call<ImportReport>("import_subscriptions", { data }),
  updateSubscription: (id: number, patch: SubscriptionPatch) => call<Subscription>("update_subscription", { id, patch }),
  listReleases: (subscriptionId: number) => call<Release[]>("list_releases", { subscriptionId }),
  listReleaseGroups: (subscriptionId: number) => call<GroupSummary[]>("list_release_groups", { subscriptionId }),
  chooseRelease: (releaseId: number, episode?: number) => call<void>("choose_release", { releaseId, episode: episode ?? null }),
  refreshSubscription: (id: number) => call<RefreshOutcome>("refresh_subscription", { id }),
  refreshAllSubscriptions: () => call<void>("refresh_all_subscriptions"),

  getDownloads: () => call<DownloadOverview>("get_downloads"),
  pauseDownload: (id: number) => call<void>("pause_download", { id }),
  resumeDownload: (id: number) => call<void>("resume_download", { id }),
  retryDownload: (id: number) => call<void>("retry_download", { id }),
  keepDownloadSource: (id: number) => call<void>("keep_download_source", { id }),
  resetDownloadEpisode: (id: number) => call<void>("reset_download_episode", { id }),
  removeDownload: (id: number, deleteFiles: boolean) => call<void>("remove_download", { id, deleteFiles }),

  listLibrary: () => call<LibraryEntry[]>("list_library"),
  listLibraryFiles: (animeId: number | null, title: string) => call<MediaFile[]>("list_library_files", { animeId, title }),
  scanLibrary: () => call<ScanReport>("scan_library"),
  importFolder: (path: string) => call<ScanReport>("import_folder", { path }),
  savePlayback: (id: number, position: number, duration: number | null, finished: boolean) =>
    call<void>("save_playback", { id, position, duration, finished }),
  deleteMediaFile: (id: number, resumeOnly?: boolean) => call<string | null>("delete_media_file", { id, resumeOnly }),
  /** 手动标记已看 / 未看（未看会清除播放进度） */
  setWatched: (ids: number[], watched: boolean, allVersions?: boolean) => call<void>("set_watched", { ids, watched, allVersions }),
  /** 同一部番的上一集 / 下一集 */
  adjacentMedia: (id: number, forward: boolean) => call<MediaFile | null>("adjacent_media", { id, forward }),
  /** 把未识别的本地番剧匹配到 Bangumi 条目（只改归属，不移动文件） */
  matchLibraryTitle: (title: string, animeId: number) => call<number>("match_library_title", { title, animeId }),
  /** 桌面版：本机媒体服务的地址前缀，网页版为 null */
  getMediaBase: () => call<string | null>("get_media_base"),
  /** 播放页：一个文件可用的字幕（外挂 + 内封文字字幕） */
  listSubtitles: (id: number) => call<SubtitleTrack[]>("list_subtitles", { id }),
  /** 播放页：主音轨的编码，以及服务器能否把它转成 AAC */
  mediaAudio: (id: number) => call<MediaAudio>("media_audio", { id }),
  /** 播放页：ASS 字幕要用的字体（MKV 附带字体与系统里的中文后备字体） */
  subtitleFonts: (id: number) => call<SubtitleFonts>("subtitle_fonts", { id }),
  /** 桌面版：macOS 找不到 mpv 时打开 mpv 官网安装页 */
  openMpvDownload: () => call<void>("open_mpv_download"),
  /** 打开番剧的 Bangumi 条目页 */
  openBangumi: async (id: number) => {
    if (isTauri) return call<void>("open_bangumi", { id });
    window.open(`https://bgm.tv/subject/${id}`, "_blank", "noopener,noreferrer");
  },

  /** 在线追番：番剧播放目录（剧集、正式文件、共享进度、继续观看） */
  getPlayCatalog: (animeId: number, cacheFirst: boolean, signal?: AbortSignal) => call<PlayCatalog>("get_play_catalog", { animeId, cacheFirst }, signal),
  /** 一集的播放目标：宿主先查正式文件，没有时（在线模式）返回候选资源；fallback 是终态不兼容后的显式回退 */
  localEpisodeAvailable: (animeId: number, episodeKey: string) => call<boolean>("local_episode_available", { animeId, episodeKey }),
  getEpisodeTarget: (animeId: number, episodeKey: string, refresh = false, fallbackMediaId?: number) =>
    call<PlayTarget>("get_episode_target", { animeId, episodeKey, refresh, fallback: fallbackMediaId == null ? null : { mediaId: fallbackMediaId } }),
  saveEpisodeProgress: (animeId: number, episodeKey: string, position: number, duration: number | null, finished: boolean, seq: number) =>
    call<boolean>("save_episode_progress", { animeId, episodeKey, position, duration, finished, seq }),
  setEpisodeWatched: (animeId: number, episodeKeys: string[], watched: boolean) =>
    call<void>("set_episode_watched", { animeId, episodeKeys, watched }),
  startSourceProbe: (animeId: number, episodeKey: string, clientId: string, all: boolean, requestId: string, allowMkv: boolean) =>
    call<ProbeSnapshot>("start_source_probe", { animeId, episodeKey, clientId, all, requestId, allowMkv }),
  getSourceProbe: (clientId: string, probeId: string) => call<ProbeSnapshot>("get_source_probe", { clientId, probeId }),
  cancelSourceProbe: (clientId: string, probeId: string) => call<void>("cancel_source_probe", { clientId, probeId }),
  reportStreamQuality: (clientId: string, playbackId: string, waits: number, waitMs: number, playedMs: number) =>
    call<void>("report_stream_quality", { clientId, playbackId, waits, waitMs, playedMs }),
  createStream: (animeId: number, episodeKey: string, candidateId: string, clientId: string, idemKey: string, fallbackMediaId?: number, probeId?: string) =>
    call<StreamStart>("create_stream", { animeId, episodeKey, candidateId, clientId, idemKey, probeId, fallback: fallbackMediaId == null ? null : { mediaId: fallbackMediaId } }),
  streamHeartbeat: (playbackId: string, clientId: string) => call<LeaseView>("stream_heartbeat", { playbackId, clientId }),
  confirmStreamFile: (playbackId: string, clientId: string, fileIndex: number) => call<LeaseView>("confirm_stream_file", { playbackId, clientId, fileIndex }),
  releaseStream: (playbackId: string, clientId: string) => call<void>("release_stream", { playbackId, clientId }),
  /** 桌面本地：在线播放交给 mpv（租约原子转交） */
  playStreamExternal: (playbackId: string, clientId: string) => call<void>("play_stream_external", { playbackId, clientId }),

  /** 一集的弹幕：远端（云服务 / 弹弹play）与本机发的合并，按时间排序 */
  getDanmaku: (animeId: number, episodeKey: string) => call<DanmakuList>("get_danmaku", { animeId, episodeKey }),
  /** 发弹幕：接入云服务时以登录账号发送（所有人可见，未登录返回 field=cloudAccount），否则只存本机 */
  sendDanmaku: (animeId: number, episodeKey: string, c: Omit<DanmakuComment, "own">) =>
    call<DanmakuComment>("send_danmaku", { animeId, episodeKey, time: c.time, mode: c.mode, color: c.color, text: c.text }),

  cloudStatus: () => call<CloudStatus>("cloud_status"),
  /** 登录引导看过了，不再弹出 */
  finishLoginGuide: () => call<void>("finish_login_guide"),
  cloudLogin: (email: string, password: string) => call<CloudAccount>("cloud_login", { email, password }),
  /** 让云服务把验证码发到邮箱；reset 用于忘记密码与改密码 */
  cloudSendCode: (email: string, purpose: "register" | "reset") => call<void>("cloud_send_code", { email, purpose }),
  cloudRegister: (email: string, password: string, displayName: string, code: string) => call<CloudAccount>("cloud_register", { email, password, displayName, code }),
  /** 用邮件验证码设新密码，其他设备上的登录全部失效 */
  cloudResetPassword: (email: string, code: string, password: string) => call<CloudAccount>("cloud_reset_password", { email, code, password }),
  cloudLogout: () => call<void>("cloud_logout"),
  /** 追番与进度的同步状态；没登录时为 null */
  cloudSyncStatus: () => call<CloudSyncStatus | null>("cloud_sync_status"),
  cloudSyncNow: () => call<CloudSyncStatus | null>("cloud_sync_now"),
  setCloudSync: (enabled: boolean) => call<CloudSyncStatus | null>("set_cloud_sync", { enabled }),
  /** 换了账号后，确认把这台设备的追番和进度合并到现在的账号 */
  cloudSyncAdopt: () => call<CloudSyncStatus | null>("cloud_sync_adopt"),
  /** 从账号同步来、还没确认下载的追番，以及预计占用与可用空间 */
  getHeldDownloads: () => call<HeldDownloads>("get_held_downloads"),
  startHeldDownloads: (ids: number[], unwatchedOnly: boolean) => call<void>("start_held_downloads", { ids, unwatchedOnly }),

  playMedia: (id: number) => call<void>("play_media", { id }),
  stopPlayer: () => call<void>("stop_player"),
  getSkipTimes: (id: number, duration: number) => call<SkipTimes>("get_skip_times", { id, duration }),
  getPlayerState: () => call<{ available: boolean; playingMediaId: number | null }>("get_player_state"),
  /** 画质增强：插帧组件（运行环境）的安装状态 */
  getEnhanceStatus: () => call<EnhanceStatus>("get_enhance_status"),
  /** 后台下载并安装插帧组件，进度通过 enhance-changed 事件通知 */
  installEnhanceRuntime: () => call<EnhanceStatus>("install_enhance_runtime"),
  /** 删除插帧组件（正在播放时会先关闭播放器） */
  removeEnhanceRuntime: () => call<EnhanceStatus>("remove_enhance_runtime"),
};

/** 插帧组件状态；unsupported：不是 Windows，也不是 macOS 15+ 的 Apple 芯片 Mac。download / disk：下载与解压后大小（字节） */
export type EnhanceStatus =
  | { state: "unsupported" }
  | { state: "missing"; download: number; disk: number }
  | { state: "ready"; disk: number }
  | { state: "installing"; downloaded: number; total: number }
  | { state: "failed"; message: string };
