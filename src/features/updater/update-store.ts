import { create } from "zustand";
import { ipc } from "@/services/ipc";
import { isWeb } from "@/services/runtime";
import type { AppError, UpdateInfo, UpdateProgress } from "@/types/app";

/** 网页版：更新器拉镜像、重建容器后页面会自动刷新；这么久还没刷新就当作失败 */
const WEB_UPDATE_TIMEOUT = 10 * 60 * 1000;

export type UpdatePhase = "idle" | "checking" | "downloading" | "installing" | "error";

interface UpdateState {
  info: UpdateInfo | null;
  open: boolean;
  phase: UpdatePhase;
  progress: UpdateProgress | null;
  error: string | null;
  /** 本次运行中用户点过「稍后」的版本：自动检查不再为它弹窗，手动检查照常 */
  dismissed: string | null;
  /** 检查新版本；manual 为用户主动点的，返回结果交给调用方提示 */
  check: (manual: boolean) => Promise<UpdateInfo | null>;
  install: () => Promise<void>;
  setProgress: (p: UpdateProgress) => void;
  close: () => void;
}

export const useUpdateStore = create<UpdateState>((set, get) => ({
  info: null,
  open: false,
  phase: "idle",
  progress: null,
  error: null,
  dismissed: null,

  check: async (manual) => {
    // 正在下载或安装时不打断
    if (get().phase === "downloading" || get().phase === "installing") return get().info;
    set({ phase: "checking", error: null });
    try {
      const info = await ipc.checkUpdate();
      const show = !!info && (manual || info.version !== get().dismissed);
      set({ info, phase: "idle", open: show || (get().open && !!info) });
      return info;
    } catch (e) {
      set({ phase: "idle" });
      if (manual) throw e;
      console.warn("自动检查更新失败", e);
      return null;
    }
  },

  install: async () => {
    set({ phase: "downloading", progress: null, error: null });
    try {
      // 桌面版成功时应用会重启，这个调用不会正常返回；网页版返回表示更新器已开始更新，等服务恢复后页面自动刷新
      await ipc.installUpdate();
      set({ phase: "installing" });
      if (isWeb) {
        window.setTimeout(() => {
          if (get().phase === "installing") set({ phase: "error", error: "更新没有完成，请查看 aninest-updater 容器的日志" });
        }, WEB_UPDATE_TIMEOUT);
      }
    } catch (e) {
      set({ phase: "error", error: (e as AppError).message });
    }
  },

  setProgress: (p) => {
    const done = p.total !== null && p.downloaded >= p.total;
    set({ progress: p, phase: done && get().phase === "downloading" ? "installing" : get().phase });
  },

  close: () => {
    const { phase, info } = get();
    if (phase === "downloading" || phase === "installing") return;
    set({ open: false, dismissed: info?.version ?? null, phase: "idle", error: null });
  },
}));
