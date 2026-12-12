// 与 src-tauri/src/config/settings.rs 保持一致。
export type Language = "zh-CN" | "en-US";
export type Theme = "dark" | "light" | "system";
export type OrganizeMode = "hardlinkFirst" | "copy";
export type Resolution = "2160p" | "1080p" | "720p" | "any";
export type SubtitleLanguage = "zh-Hans" | "zh-Hant" | "any";
/** 字幕降级档位：另一种中文，或未标注字幕（生肉、日语等） */
export type SubtitleFallback = "zh-Hans" | "zh-Hant" | "unknown";
export type BangumiMirror = "off" | "bgmLat" | "anibt" | "custom";
/** 预设备用源的图片地址，与后端 `NetworkSettings::mirror_hosts` 一致 */
const MIRROR_IMAGE_HOSTS: Record<Exclude<BangumiMirror, "off" | "custom">, string> = {
  bgmLat: "https://lain.bgm.lat",
  anibt: "https://bgmimg.anibt.net",
};
/** 当前备用源的图片地址（不带末尾斜杠），没有则为 null */
export function mirrorImageHost(n: Settings["network"]): string | null {
  if (n.bangumiMirror === "off") return null;
  if (n.bangumiMirror === "custom") return n.bangumiApiUrl && n.bangumiImageUrl ? n.bangumiImageUrl.replace(/\/+$/, "") : null;
  return MIRROR_IMAGE_HOSTS[n.bangumiMirror];
}
/** 是否启用了备用数据源（自定义但没填接口地址视同关闭，与后端 `mirror_hosts` 一致） */
export function mirrorEnabled(n: Settings["network"]): boolean {
  return n.bangumiMirror !== "off" && (n.bangumiMirror !== "custom" || n.bangumiApiUrl.trim() !== "");
}
/** 资源来源取值：全部资源站 */
export const ALL_SITES = "all";
/** search：关键字搜索 RSS；bangumiPage：先找番剧页再订阅（结果可信） */
export type SiteKind = "search" | "bangumiPage";
/** 用户添加的资源站（程序不内置任何站点地址） */
export interface Site {
  id: string;
  name: string;
  kind: SiteKind;
  /** 搜索型：带 {keyword} 的 RSS 地址；番剧页型：站点根地址 */
  url: string;
  originalName: boolean;
  /** 停用的站点保留在列表里，但不参与搜索 */
  enabled: boolean;
}
export interface DetectedSite {
  site: Site;
  /** 用示例番名试搜到的条数 */
  items: number;
  keyword: string;
}
export type LogLevel = "error" | "warn" | "info" | "debug" | "trace";
/** 宿主的业务模式：资源库模式按订阅自动下载入库；在线追番模式只在播放时临时下载当前集 */
export type WatchMode = "library" | "online";

export interface Settings {
  general: {
    language: Language;
    theme: Theme;
    launchAtLogin: boolean;
    minimizeToTray: boolean;
    /** 旧版服务端没有这个字段（视为资源库模式） */
    watchMode?: WatchMode;
    autoProbe?: boolean;
    prefetchNext?: boolean;
    probeConcurrency?: number;
  };
  storage: {
    downloadDir: string;
    libraryDir: string;
    organizeMode: OrganizeMode;
    /** 目录已保存或确认；新安装的默认值只是建议路径。旧版服务端没有这个字段 */
    dirsConfirmed?: boolean;
  };
  download: {
    maxDownloadKib: number;
    maxUploadKib: number;
    maxActiveDownloads: number;
    seedAfterComplete: boolean;
    /** 分享率达到该值后停止做种，0 表示不限 */
    seedRatioLimit: number;
    /** 做种时长达到该值（分钟）后停止做种，0 表示不限 */
    seedTimeLimitMinutes: number;
    /** 停止做种后删除下载目录里的副本（仅已整理进媒体库的任务） */
    deleteAfterSeeding: boolean;
    /** BT 监听端口，0 表示随机；Docker 版由 BT_PORT 决定 */
    listenPort: number;
    /** 合集只下载缺的集，跳过 NCOP/NCED/CM/PV 等附带视频 */
    skipUnneededFiles: boolean;
  };
  subscription: {
    preferredResolution: Resolution;
    /** 没有首选清晰度的版本时依次接受的清晰度，按顺序；为空则只要首选 */
    resolutionFallback: Exclude<Resolution, "any">[];
    subtitleLanguage: SubtitleLanguage;
    /** 没有首选字幕的版本时依次接受的字幕，按顺序；为空则只要首选 */
    subtitleFallback: SubtitleFallback[];
    refreshIntervalMinutes: number;
    /** 某个资源站的 id，或 "all" */
    source: string;
    sites: Site[];
    /** 新集出现后等待更好版本的分钟数，0 表示立即选择 */
    waitMinutes: number;
    /** 旧设置，已并入 subtitleFallback：为真时视同降级顺序末尾有 "unknown" */
    allowUnknownSubtitle: boolean;
    /** 下载停滞换源的监测周期（分钟） */
    switchWindowMinutes: number;
    /** 一个监测周期内至少应增加的进度（百分点），不足时追加其他版本并行下载 */
    switchMinProgress: number;
    /** 自动洗版：一周内且尚未观看的集出现明显更好的版本时自动替换（同组修正版不换） */
    speedSelection: boolean;
    autoUpgrade: boolean;
    /** 全局排除词：对所有订阅生效（逗号或空格分隔，/…/ 为正则） */
    excludeWords: string;
    /** 选种方式：自动挑最优种，或追番时指定字幕组与版本 */
    selectionMode: SelectionMode;
  };
  player: {
    autoPlayNext: boolean;
    resumePlayback: boolean;
    hardwareDecoding: boolean;
    /** 有片头片尾时间时自动跳过；关闭时只显示跳过按钮或提示 */
    autoSkip: boolean;
    /** 2× 插帧（RIFE，仅 Windows，需先下载插帧组件） */
    interpolation: boolean;
    /** 插帧的处理高度：片源更高时只在这个高度生成中间帧，原始帧保持原画 */
    interpolationHeight: InterpolationHeight;
    /** 中间帧后处理（C+）：静止的字幕、台标不被拖动 */
    interpolationEnhance: boolean;
    /** 超分：AMD FSR 1 着色器，只在画面需要放大时生效 */
    upscale: boolean;
    upscaleSharpness: UpscaleSharpness;
  };
  network: {
    proxyUrl: string;
    /** 官方 Bangumi 连不上时改用的备用数据源 */
    bangumiMirror: BangumiMirror;
    /** 自定义备用源的接口地址 */
    bangumiApiUrl: string;
    /** 自定义备用源的图片地址，留空则图片走官方 */
    bangumiImageUrl: string;
    /** 搜索结果也包含 Bangumi 的 WEB 类条目（只在搜索里出现） */
    bangumiWeb: boolean;
  };
  diagnostics: {
    logLevel: LogLevel;
  };
  notification: NotificationSettings;
}

/** 推送渠道，与后端 `notify::Channel` 一致 */
export type NotificationChannel = "system" | "telegram" | "bark";
/** 凭据字段在界面上的掩码，原样提交表示不变 */
export const SECRET_MASK = "********";

export interface NotificationSettings {
  events: {
    /** 新集下载完成并入库 */
    libraryAdded: boolean;
    /** 下载彻底失败 */
    downloadFailed: boolean;
    /** 磁盘空间不足 */
    diskLow: boolean;
    /** 缺集提醒 */
    episodeMissing: boolean;
    /** 有新版本 */
    updateAvailable: boolean;
  };
  /** 桌面系统通知（服务端版没有） */
  system: { enabled: boolean };
  telegram: { enabled: boolean; botToken: string; chatId: string; apiUrl: string };
  bark: { enabled: boolean; serverUrl: string; deviceKey: string };
}

export type SettingsPatch = { [K in keyof Settings]?: Partial<Settings[K]> };

/** auto：自动挑最优种、下载不动跨组换种；pinnedGroup：追番时选定字幕组与版本，只用该组 */
export type SelectionMode = "auto" | "pinnedGroup";

export type InterpolationHeight = "540" | "720" | "1080" | "source";
export type UpscaleSharpness = "low" | "medium" | "high";
