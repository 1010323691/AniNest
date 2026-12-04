import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { isTauri } from "@/services/runtime";

export function useWindowControls() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!isTauri) return;
    const win = getCurrentWindow();
    let unlisten: (() => void) | undefined;
    let disposed = false;
    const sync = () => void win.isMaximized().then((v) => !disposed && setMaximized(v));
    sync();
    void win.onResized(sync).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  return {
    maximized,
    minimize: () => isTauri && void getCurrentWindow().minimize(),
    toggleMaximize: () => isTauri && void getCurrentWindow().toggleMaximize(),
    close: () => isTauri && void getCurrentWindow().close(),
  };
}
