export interface AppInfo {
  name: string;
  version: string;
  platform: string;
  /** desktop：桌面窗口；server：NAS / Docker 上的网页服务 */
  mode: "desktop" | "server" | "android";
  dataDir: string;
  logDir: string;
  /** 首次运行：显示引导向导 */
  onboarding: boolean;
}

/** 网页版访问控制状态 */
export interface AuthStatus {
  /** env：环境变量固定密码；stored：网页上设置的密码；setup：还没设置；off：已关闭访问控制 */
  mode: "stored" | "setup" | "off";
  authenticated: boolean;
  minLength: number;
}

/** 网络检测：官方 Bangumi（off）与预设备用源 */
export interface NetworkProbe {
  mirror: "off" | "bgmLat" | "anibt";
  ok: boolean;
  latencyMs: number;
  error: string | null;
}

export interface ImportReport {
  settings: boolean;
  subscriptionsAdded: number;
  subscriptionsSkipped: number;
  playbackRestored: number;
  /** 剧集级观看进度（含在线播放）；旧版服务端没有 */
  episodesRestored?: number;
}

/** 检查到的新版本（桌面版自动更新） */
export interface UpdateInfo {
  version: string;
  currentVersion: string;
  notes: string | null;
  /** 分语言的更新说明，取自 GitHub Release 正文 */
  notesI18n: Partial<Record<"zh-CN" | "en-US", string[]>> | null;
  date: string | null;
  /** 网页版：配置了更新器，可以一键更新；否则提示手动更新命令。桌面版不返回 */
  canInstall?: boolean;
  /** Android：APK 大小（字节） */
  size?: number;
}

/** 某个版本的 Release 更新说明（升级后的「更新内容」弹窗用），英文没写时只有 zh-CN */
export interface ReleaseNotes {
  version: string;
  date: string | null;
  notes: Partial<Record<"zh-CN" | "en-US", string[]>>;
}

/** 更新包下载进度 */
export interface UpdateProgress {
  downloaded: number;
  total: number | null;
}

export type Location = "data" | "logs" | "download" | "library" | "screenshots";

export type RunMode = "local" | "remote";
export type DesktopBootMode = "local" | "remote" | "pending" | "web";

export interface RemoteProfile {
  id: string;
  name: string;
  url: string;
  lastConnectedAt: number | null;
}

export interface ClientPrefs {
  language: "zh-CN" | "en-US";
  theme: "dark" | "light" | "system";
  launchAtLogin: boolean;
  minimizeToTray: boolean;
}

export interface BootstrapConfig {
  schemaVersion: number;
  runMode: RunMode | null;
  activeProfileId: string | null;
  profiles: RemoteProfile[];
  prefs: ClientPrefs;
}

export type RemoteConnectionState =
  | { state: "disconnected" }
  | { state: "connecting" }
  | { state: "connected"; serverVersion: string }
  | { state: "setupRequired"; serverVersion: string }
  | { state: "authRequired"; serverVersion: string }
  | { state: "incompatible"; serverVersion: string; message: string }
  | { state: "error"; message: string };

export interface RemoteConnectionTest {
  ok: boolean;
  url: string;
  serverVersion: string | null;
  apiVersion: number | null;
  compatible: boolean;
  authMode: string | null;
  authenticated: boolean;
  minPasswordLength: number | null;
  latencyMs: number;
  error: string | null;
}

export interface RuntimeContext {
  isDesktopShell: boolean;
  mode: DesktopBootMode;
  activeProfile: RemoteProfile | null;
  connectionState: RemoteConnectionState | null;
  serverVersion: string | null;
  prefs: ClientPrefs | null;
}

export interface ModeSwitchReadiness {
  activeDownloads: number;
  canSwitch: boolean;
  warnings: string[];
}

/** Rust 端 `AppError` 的序列化形态。 */
export interface AppError {
  code: "database" | "io" | "serde" | "validation" | "platform" | "network" | "notFound" | "conflict" | "cancelled" | "unauthorized" | "tooManyRequests" | "unknown";
  message: string;
  field: string | null;
  /** 可翻译的文案键（`errors.<key>`）与插值参数；有翻译时 `message` 已替换为当前语言 */
  key?: string | null;
  params?: Record<string, string>;
}

/** 保存位置不可用的原因（与 src-tauri/src/core/policy.rs 一致） */
export type StorageIssue =
  | { code: "unconfirmed" }
  | { code: "unavailable"; field: string; path: string; detail: string }
  | { code: "notMounted"; path: string };

/** 业务模式与自动下载状态（get_watch_status）。旧版服务端没有这个命令 */
export interface WatchStatus {
  watchMode: import("./settings").WatchMode;
  gate: "open" | "online" | "storageNotReady";
  autoDownload: boolean;
  storage: { ready: boolean; issues: StorageIssue[] };
  onlineSupported: boolean;
  sites: number;
  enabledSites: number;
}
