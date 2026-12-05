export interface AppInfo {
  name: string;
  version: string;
  platform: string;
  /** desktop：桌面窗口；server：NAS / Docker 上的网页服务 */
  mode: "desktop" | "server";
  dataDir: string;
  logDir: string;
  /** 服务端版设置了访问密码：复制给外部播放器的链接需要另填凭据 */
  passwordProtected: boolean;
  /** 首次运行：显示引导向导 */
  onboarding: boolean;
}

/** 网页版访问控制状态 */
export interface AuthStatus {
  /** env：环境变量固定密码；stored：网页上设置的密码；setup：还没设置；off：已关闭访问控制 */
  mode: "env" | "stored" | "setup" | "off";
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

/** Rust 端 `AppError` 的序列化形态。 */
export interface AppError {
  code: "database" | "io" | "serde" | "validation" | "platform" | "network" | "notFound" | "conflict" | "cancelled" | "unauthorized" | "tooManyRequests" | "unknown";
  message: string;
  field: string | null;
  /** 可翻译的文案键（`errors.<key>`）与插值参数；有翻译时 `message` 已替换为当前语言 */
  key?: string | null;
  params?: Record<string, string>;
}
