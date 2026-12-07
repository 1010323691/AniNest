import { create } from "zustand";
import { persist } from "zustand/middleware";

export type LocalTheme = "dark" | "light" | "system";

interface UiState {
  sidebarCollapsed: boolean;
  /** 用户手动展开或收起过侧栏：平板上不再按宽度自动收起 */
  sidebarTouched: boolean;
  toggleSidebar: () => void;
  setSidebarCollapsed: (collapsed: boolean) => void;
  /** 是否已提示过「关闭窗口后留在托盘」 */
  trayHintShown: boolean;
  markTrayHintShown: () => void;
  /** 手机端主题：按设备保存在本机，默认浅色，不影响 PC 与服务端设置 */
  mobileTheme: LocalTheme;
  setMobileTheme: (theme: LocalTheme) => void;
}

/** 纯界面偏好，保存在 WebView 本地存储，不进入后端设置。 */
export const useUiStore = create<UiState>()(
  persist(
    (set) => ({
      sidebarCollapsed: false,
      sidebarTouched: false,
      toggleSidebar: () => set((s) => ({ sidebarCollapsed: !s.sidebarCollapsed, sidebarTouched: true })),
      setSidebarCollapsed: (sidebarCollapsed) => set({ sidebarCollapsed, sidebarTouched: true }),
      trayHintShown: false,
      markTrayHintShown: () => set({ trayHintShown: true }),
      mobileTheme: "light",
      setMobileTheme: (mobileTheme) => set({ mobileTheme }),
    }),
    { name: "aninest.ui" },
  ),
);
