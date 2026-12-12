import { useSyncExternalStore } from "react";
import type { DesktopBootMode, RuntimeContext } from "@/types/app";

/** 运行形态：桌面壳（Tauri 窗口）或浏览器网页版（NAS / Docker 上的服务端） */
export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
export const isWeb = !isTauri;
export const isAndroid = isTauri && (import.meta.env.TAURI_ENV_PLATFORM === "android" || /Android/i.test(navigator.userAgent));
if (isAndroid) document.documentElement.classList.add("android-shell");
export const isDesktopShell = isTauri && !isAndroid;

let localMediaBase: string | null = null;

let runtimeCtx: RuntimeContext = {
  isDesktopShell,
  mode: isTauri ? "local" : "web",
  activeProfile: null,
  connectionState: null,
  serverVersion: null,
  prefs: null,
};

const ctxListeners = new Set<() => void>();

export function setRuntimeContext(next: RuntimeContext) {
  runtimeCtx = next;
  ctxListeners.forEach((fn) => fn());
}

export function getRuntimeContext(): RuntimeContext {
  return runtimeCtx;
}

export function useRuntimeContext(): RuntimeContext {
  return useSyncExternalStore(
    (cb) => {
      ctxListeners.add(cb);
      return () => ctxListeners.delete(cb);
    },
    () => runtimeCtx,
  );
}

/** 当前运行模式：`local` | `remote` | `pending` | `web` */
export const currentMode = (): DesktopBootMode => runtimeCtx.mode;

/** 桌面本地一体模式：运行本地业务后端（libtorrent、SQLite、mpv） */
export const isDesktopLocal = () => isDesktopShell && runtimeCtx.mode === "local";

/** 桌面远程客户端模式：连接 Docker 服务端，无本地业务后端 */
export const isDesktopRemote = () => isDesktopShell && runtimeCtx.mode === "remote";

/** 桌面端全新安装尚未选择运行模式 */
export const isPendingMode = () => isDesktopShell && runtimeCtx.mode === "pending";

/** 业务后端位于远程 Docker 服务端（浏览器网页版 或 桌面远程客户端模式） */
export const isRemoteBackend = () => isWeb || isDesktopRemote();

/** 桌面端：启动时记下本机媒体服务（本地模式）或本机媒体代理（远程模式）的地址 */
export function setMediaBase(base: string | null) {
  localMediaBase = base;
}

/** 媒体与字幕接口的地址前缀：网页版是网页自身的地址，桌面版是只监听本机的服务/代理（路径里带随机令牌） */
export const mediaBase = () => localMediaBase ?? window.location.origin;

/** 后端给出的 `/api/...` 相对路径（字幕、字体）转成完整地址。不能用 new URL：桌面版的前缀带路径，会被绝对路径覆盖 */
export const mediaHref = (path: string) => (/^https?:/i.test(path) ? path : `${mediaBase()}${path}`);

/** 媒体文件地址（支持 Range） */
export const mediaUrl = (id: number) => mediaHref(`/api/media/${id}`);

/** 外部播放器签名链接的基础地址：网页版是当前页面 origin，桌面远程模式是远端 Docker 服务端地址 */
export const externalMediaOrigin = () =>
  isDesktopRemote() ? (runtimeCtx.activeProfile?.url ?? window.location.origin) : window.location.origin;

type Handler = () => void;
const handlers = new Map<string, Set<Handler>>();
export const SERVER_RECONNECTED_EVENT = "aninest:server-reconnected";
let source: EventSource | null = null;

/** 网页版后台事件（SSE）：所有组件共用一条连接，断线由浏览器自动重连 */
export function onServerEvent(event: string, handler: Handler): () => void {
  if (!source) {
    source = new EventSource("/api/events");
    let needsRefresh = false;
    source.addEventListener("error", () => { needsRefresh = true; });
    source.addEventListener("open", () => {
      if (needsRefresh) window.dispatchEvent(new Event(SERVER_RECONNECTED_EVENT));
      needsRefresh = true;
    });
  }
  let set = handlers.get(event);
  if (!set) {
    const fresh = new Set<Handler>();
    handlers.set(event, fresh);
    source.addEventListener(event, () => fresh.forEach((h) => h()));
    set = fresh;
  }
  set.add(handler);
  return () => set.delete(handler);
}
