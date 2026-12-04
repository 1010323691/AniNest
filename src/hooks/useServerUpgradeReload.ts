import { useEffect } from "react";
import { ipc } from "@/services/ipc";
import { isWeb, onServerEvent } from "@/services/runtime";

/** 本页面加载时服务端的版本号，在首次取到时记下 */
let loadedVersion: string | null = null;

/**
 * 网页版：Docker 容器被更新器换成新版本后，打开着的页面还是旧界面。
 * 后台事件连接每次（重新）连上时比对服务端版本，变了就刷新页面，刷新后照常弹「更新内容」。
 */
export function useServerUpgradeReload() {
  useEffect(() => {
    if (!isWeb) return;
    return onServerEvent("open", () => {
      void ipc
        .getAppInfo()
        .then(({ version }) => {
          if (loadedVersion === null) loadedVersion = version;
          else if (version !== loadedVersion) window.location.reload();
        })
        .catch(() => {});
    });
  }, []);
}
