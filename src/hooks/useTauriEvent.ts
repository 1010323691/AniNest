import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";

import { isTauri, onServerEvent } from "@/services/runtime";

/** 订阅后端事件，组件卸载时自动取消。 */
export function useTauriEvent<T>(event: string, handler: (payload: T) => void) {
  const ref = useRef(handler);
  ref.current = handler;
  useEffect(() => {
    if (!isTauri) return onServerEvent(event, () => ref.current(undefined as T));
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void listen<T>(event, (e) => ref.current(e.payload)).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [event]);
}
