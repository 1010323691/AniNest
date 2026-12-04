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

export type Location = "data" | "logs" | "download" | "library";

/** Rust 端 `AppError` 的序列化形态。 */
export interface AppError {
  code: "database" | "io" | "serde" | "validation" | "platform" | "network" | "notFound" | "conflict" | "cancelled" | "unknown";
  message: string;
  field: string | null;
}
