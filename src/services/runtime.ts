/** 运行形态：桌面版（Tauri 窗口）或网页版（NAS / Docker 上的服务端，浏览器访问） */
export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
export const isWeb = !isTauri;

/** 网页版媒体文件地址（支持 Range，可直接交给 VLC、mpv、Infuse 等外部播放器） */
export const mediaUrl = (id: number) => `${window.location.origin}/api/media/${id}`;

type Handler = () => void;
const handlers = new Map<string, Set<Handler>>();
let source: EventSource | null = null;

/** 网页版后台事件（SSE）：所有组件共用一条连接，断线由浏览器自动重连 */
export function onServerEvent(event: string, handler: Handler): () => void {
  if (!source) source = new EventSource("/api/events");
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
