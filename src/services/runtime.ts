/** 运行形态：桌面版（Tauri 窗口）或网页版（NAS / Docker 上的服务端，浏览器访问） */
export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
export const isWeb = !isTauri;

let localMediaBase: string | null = null;

/** 桌面版：启动时记下本机媒体服务的地址（`get_media_base`），播放页从这里读取媒体与字幕 */
export function setMediaBase(base: string | null) {
  localMediaBase = base;
}

/** 媒体与字幕接口的地址前缀：网页版是网页自身的地址，桌面版是只监听本机的媒体服务（路径里带随机令牌） */
export const mediaBase = () => localMediaBase ?? window.location.origin;

/** 后端给出的 `/api/...` 相对路径（字幕、字体）转成完整地址。不能用 new URL：桌面版的前缀带路径，会被绝对路径覆盖 */
export const mediaHref = (path: string) => (/^https?:/i.test(path) ? path : `${mediaBase()}${path}`);

/** 媒体文件地址（支持 Range；网页版还可直接交给 VLC、mpv、Infuse 等外部播放器） */
export const mediaUrl = (id: number) => mediaHref(`/api/media/${id}`);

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
