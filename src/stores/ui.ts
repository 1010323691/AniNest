import { create } from "zustand";
import { persist } from "zustand/middleware";

interface UiState {
  sidebarCollapsed: boolean;
  toggleSidebar: () => void;
  /** 是否已提示过「关闭窗口后留在托盘」 */
  trayHintShown: boolean;
  markTrayHintShown: () => void;
}

/** 纯界面偏好，保存在 WebView 本地存储，不进入后端设置。 */
export const useUiStore = create<UiState>()(
  persist(
    (set) => ({
      sidebarCollapsed: false,
      toggleSidebar: () => set((s) => ({ sidebarCollapsed: !s.sidebarCollapsed })),
      trayHintShown: false,
      markTrayHintShown: () => set({ trayHintShown: true }),
    }),
    { name: "aninest.ui" },
  ),
);
