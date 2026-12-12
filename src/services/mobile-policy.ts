import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { isAndroid } from "./runtime";

type Policy = { metered: boolean; allowed: boolean; data: boolean; probe: boolean };
let current: Policy = { metered: isAndroid, allowed: false, data: false, probe: false };
const listeners = new Set<() => void>();
let revision = 0;
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};

export function useMobilePolicy() {
  return useSyncExternalStore(subscribe, () => current);
}

export async function mobilePolicy(key?: "data" | "probe" | "confirm", value?: boolean) {
  if (!isAndroid) return current;
  const generation = ++revision;
  const state = await invoke<Policy>("api", { cmd: "android_media", args: { action: "network", key, value } });
  if (revision === generation) {
    current = state;
    listeners.forEach(notify => notify());
  }
  return state;
}

if (isAndroid) {
  const refresh = () => { void mobilePolicy().catch(() => {}); };
  window.addEventListener("ani-network", refresh);
  document.addEventListener("visibilitychange", refresh);
  refresh();
}
