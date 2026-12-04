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
}

/** 检查到的新版本（桌面版自动更新） */
export interface UpdateInfo {
  version: string;
  currentVersion: string;
  notes: string | null;
  /** 分语言的更新说明，打包脚本从 changelog.json 生成 */
  notesI18n: Partial<Record<"zh-CN" | "en-US", string[]>> | null;
  date: string | null;
}

/** 更新包下载进度 */
export interface UpdateProgress {
  downloaded: number;
  total: number | null;
}

export type Location = "data" | "logs" | "download" | "library";

/** Rust 端 `AppError` 的序列化形态。 */
export interface AppError {
  code: "database" | "io" | "serde" | "validation" | "platform" | "network" | "notFound" | "conflict" | "cancelled" | "unknown";
  message: string;
  field: string | null;
}
