import { create } from "zustand";
import { ipc } from "@/services/ipc";
import i18n from "@/i18n";
import { isAndroid, isWeb } from "@/services/runtime";
import type { AppError, UpdateInfo, UpdateProgress } from "@/types/app";

/** 网页版：更新器拉镜像、重建容器后页面会自动刷新；这么久还没刷新就当作失败 */
const WEB_UPDATE_TIMEOUT = 10 * 60 * 1000;
const WEB_POLL_INTERVAL = 3000;

/**
 * 网页版更新中：轮询服务端，版本变了就刷新页面（不只靠后台事件重连，反向代理返回 502 时浏览器会放弃重连）；
 * 更新器后来报错就显示出来；服务重启期间请求失败是正常的，忽略即可。
 */
function watchWebUpdate(current: string, isActive: () => boolean, fail: (message: string) => void) {
  const started = Date.now();
  const tick = async () => {
    if (!isActive()) return;
    if (Date.now() - started > WEB_UPDATE_TIMEOUT) return fail(i18n.t("updater.webTimeout"));
    try {
      const { version } = await ipc.getAppInfo();
      if (version !== current) return window.location.reload();
      const error = await ipc.installStatus();
      if (error) return fail(error.message);
    } catch {
      // 服务正在重启
    }
    window.setTimeout(() => void tick(), WEB_POLL_INTERVAL);
  };
  window.setTimeout(() => void tick(), WEB_POLL_INTERVAL);
}

/** 用户选择「跳过此版本」的版本号：自动检查不再提示它（手动检查照常），出了更新的版本再提示 */
const SKIP_KEY = "aninest.update.skipped";

function readSkipped(): string | null {
  try {
    return localStorage.getItem(SKIP_KEY);
  } catch {
    return null;
  }
}

export type UpdatePhase = "idle" | "checking" | "downloading" | "installing" | "error";

interface UpdateState {
  info: UpdateInfo | null;
  open: boolean;
  phase: UpdatePhase;
  progress: UpdateProgress | null;
  error: string | null;
  /** 本次运行中用户点过「稍后」的版本：自动检查不再为它弹窗，手动检查照常 */
  dismissed: string | null;
  /** 持久化的「跳过此版本」 */
  skipped: string | null;
  /** 最近一次检查成功的时间（毫秒），0 表示本次运行还没成功检查过 */
  checkedAt: number;
  /** 检查新版本；manual 为用户主动点的，返回结果交给调用方提示 */
  check: (manual: boolean) => Promise<UpdateInfo | null>;
  install: () => Promise<void>;
  setProgress: (p: UpdateProgress) => void;
  close: () => void;
  /** 跳过当前提示的版本并关闭弹窗 */
  skip: () => void;
}

export const useUpdateStore = create<UpdateState>((set, get) => ({
  info: null,
  open: false,
  phase: "idle",
  progress: null,
  error: null,
  dismissed: null,
  skipped: readSkipped(),
  checkedAt: 0,

  check: async (manual) => {
    // 正在下载或安装时不打断
    if (get().phase === "downloading" || get().phase === "installing") return get().info;
    set({ phase: "checking", error: null });
    try {
      const info = await ipc.checkUpdate();
      const show = !!info && (manual || (info.version !== get().dismissed && info.version !== get().skipped));
      set({ info, phase: "idle", open: show || (get().open && !!info), checkedAt: Date.now() });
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
      // Android：系统安装界面已打开；用户取消安装回到应用时可再点一次，已下好的包会直接复用
      if (isAndroid) return set({ phase: "idle", progress: null });
      set({ phase: "installing" });
      const current = get().info?.currentVersion;
      if (isWeb && current) {
        watchWebUpdate(
          current,
          () => get().phase === "installing",
          (message) => set({ phase: "error", error: message }),
        );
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

  skip: () => {
    const { phase, info } = get();
    if (phase === "downloading" || phase === "installing" || !info) return;
    try {
      localStorage.setItem(SKIP_KEY, info.version);
    } catch {
      // 隐私模式等不能写入时只在本次运行内生效
    }
    set({ open: false, skipped: info.version, dismissed: info.version, phase: "idle", error: null });
  },
}));
