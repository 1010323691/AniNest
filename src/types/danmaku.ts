import type { DanmakuComment } from "@/features/danmaku/danmaku-layout";

/** ok：有远端弹幕；unconfigured：没有可用来源（没接入云服务或没登录，也没有弹弹play凭据）；unmatched：弹弹play没有这一集；failed：请求失败且没有缓存 */
export type DanmakuStatus = "ok" | "unconfigured" | "unmatched" | "failed";

export interface DanmakuList {
  status: DanmakuStatus;
  comments: DanmakuComment[];
}

/** AniNest 云服务账号 */
export interface CloudAccount {
  email: string;
  displayName: string;
}

/** available：这个版本接入了云服务；account：当前登录的账号（未登录为空） */
export interface CloudStatus {
  available: boolean;
  account: CloudAccount | null;
  /** 还没登录过、也没看过登录引导；旧版服务端没有这个字段 */
  loginGuide?: boolean;
}
