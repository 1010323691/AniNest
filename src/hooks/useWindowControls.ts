import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { isDesktopShell } from "@/services/runtime";

export function useWindowControls() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!isDesktopShell) return;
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
    minimize: () => isDesktopShell && void getCurrentWindow().minimize(),
    toggleMaximize: () => isDesktopShell && void getCurrentWindow().toggleMaximize(),
    close: () => isDesktopShell && void getCurrentWindow().close(),
  };
}
