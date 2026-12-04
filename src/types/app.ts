export interface AppInfo {
  name: string;
  version: string;
  platform: string;
  /** desktop：桌面窗口；server：NAS / Docker 上的网页服务 */
  mode: "desktop" | "server";
  dataDir: string;
  logDir: string;
}

export type Location = "data" | "logs" | "download" | "library";

/** Rust 端 `AppError` 的序列化形态。 */
export interface AppError {
  code: "database" | "io" | "serde" | "validation" | "platform" | "network" | "notFound" | "conflict" | "cancelled" | "unknown";
  message: string;
  field: string | null;
}
