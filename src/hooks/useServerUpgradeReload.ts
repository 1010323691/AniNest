import { useEffect } from "react";
import { ipc } from "@/services/ipc";
import { isWeb, onServerEvent } from "@/services/runtime";

/** 为哪个服务端版本刷新过：同一版本只刷一次，界面文件与服务端版本本来就对不上时不会反复刷新 */
const RELOADED_KEY = "aninest.reloadedFor";

async function reloadFor(version: string) {
  try {
    if (sessionStorage.getItem(RELOADED_KEY) === version) return;
    sessionStorage.setItem(RELOADED_KEY, version);
  } catch {
    return;
  }
  // 先绕过缓存取一遍首页，否则下次从主屏幕打开仍可能是旧的
  const pages = new Set([window.location.pathname + window.location.search, "/"]);
  await Promise.all([...pages].map((url) => fetch(url, { cache: "reload" }).catch(() => undefined)));
  window.location.reload();
}

/**
 * 网页版：服务端升级后，打开着的页面、浏览器缓存里的页面都还是旧界面。
 * 后台事件连接每次（重新）连上时，用这份界面自己的版本与服务端比对，不一致就刷新，刷新后照常弹「更新内容」。
 */
export function useServerUpgradeReload() {
  useEffect(() => {
    if (!isWeb || import.meta.env.DEV) return;
    return onServerEvent("open", () => {
      void ipc
        .getAppInfo()
        .then(({ version }) => (version === __APP_VERSION__ ? undefined : reloadFor(version)))
        .catch(() => {});
    });
  }, []);
}
