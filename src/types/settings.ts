// 与 src-tauri/src/config/settings.rs 保持一致。
export type Language = "zh-CN" | "en-US";
export type Theme = "dark" | "light" | "system";
export type OrganizeMode = "hardlinkFirst" | "copy";
export type Resolution = "2160p" | "1080p" | "720p" | "any";
export type SubtitleLanguage = "zh-Hans" | "zh-Hant" | "any";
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
}
export interface DetectedSite {
  site: Site;
  /** 用示例番名试搜到的条数 */
  items: number;
  keyword: string;
}
export type LogLevel = "error" | "warn" | "info" | "debug" | "trace";

export interface Settings {
  general: {
    language: Language;
    theme: Theme;
    launchAtLogin: boolean;
    minimizeToTray: boolean;
  };
  storage: {
    downloadDir: string;
    libraryDir: string;
    organizeMode: OrganizeMode;
  };
  download: {
    maxDownloadKib: number;
    maxUploadKib: number;
    maxActiveDownloads: number;
    seedAfterComplete: boolean;
  };
  subscription: {
    preferredResolution: Resolution;
    subtitleLanguage: SubtitleLanguage;
    refreshIntervalMinutes: number;
    /** 某个资源站的 id，或 "all" */
    source: string;
    sites: Site[];
    /** 新集出现后等待更好版本的分钟数，0 表示立即选择 */
    waitMinutes: number;
    /** 等待 24 小时仍无中字时允许未标注字幕的资源 */
    allowUnknownSubtitle: boolean;
    /** 下载多久无进度就自动换源（小时） */
    stallHours: number;
    autoUpgrade: boolean;
  };
  player: {
    autoPlayNext: boolean;
    resumePlayback: boolean;
    hardwareDecoding: boolean;
  };
  network: {
    proxyUrl: string;
  };
  diagnostics: {
    logLevel: LogLevel;
  };
}

export type SettingsPatch = { [K in keyof Settings]?: Partial<Settings[K]> };
