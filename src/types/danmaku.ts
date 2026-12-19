import type { DanmakuComment } from "@/features/danmaku/danmaku-layout";

/** ok：有远端弹幕；unconfigured：没有云服务也没有弹弹play凭据；unmatched：弹弹play没有这一集；failed：请求失败且没有缓存 */
export type DanmakuStatus = "ok" | "unconfigured" | "unmatched" | "failed";

export interface DanmakuList {
  status: DanmakuStatus;
  comments: DanmakuComment[];
}
