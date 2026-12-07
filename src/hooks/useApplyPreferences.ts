import { useEffect, useRef } from "react";
import i18n from "@/i18n";

const BOOT_KEY = "aninest.boot";

/** 记住主题与语言，供下次启动时在界面渲染前应用（public/boot.js），避免闪烁。 */
function saveBoot(values: { theme?: string; language?: string }) {
  try {
    const cur = JSON.parse(localStorage.getItem(BOOT_KEY) ?? "{}") as Record<string, string>;
    localStorage.setItem(BOOT_KEY, JSON.stringify({ ...cur, ...values }));
  } catch {
    /* 存储不可用时忽略 */
  }
}

/** 将主题与语言设置应用到界面。 */
export function useApplyPreferences(theme: "dark" | "light" | "system" | undefined, language: "zh-CN" | "en-US" | undefined) {
  const applied = useRef(false);

  useEffect(() => {
    // 设置读回来之前沿用 boot.js 已应用的主题，不先切回「跟随系统」再切回来
    if (!theme) return;
    const root = document.documentElement;
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = theme === "dark" || (theme === "system" && media.matches);
      // 首次应用不做过渡；之后切换主题时短暂启用颜色过渡，切换更柔和
      if (applied.current && root.classList.contains("dark") !== dark) {
        root.classList.add("theme-transition");
        window.setTimeout(() => root.classList.remove("theme-transition"), 200);
      }
      applied.current = true;
      root.classList.toggle("dark", dark);
      root.style.colorScheme = dark ? "dark" : "light";
      // 手机浏览器状态栏 / 主屏 App 顶栏颜色跟随主题
      document.querySelector('meta[name="theme-color"]')?.setAttribute("content", dark ? "#10131a" : "#ffffff");
      saveBoot({ theme });
    };
    apply();
    if (theme !== "system") return;
    media.addEventListener("change", apply);
    return () => media.removeEventListener("change", apply);
  }, [theme]);

  useEffect(() => {
    if (language && i18n.language !== language) {
      void i18n.changeLanguage(language);
      document.documentElement.lang = language;
      saveBoot({ language });
    }
  }, [language]);
}
