import { useEffect } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";

/**
 * 发弹幕时未登录：提示去设置页登录（ADR 0012，只在这里引导登录）。
 * DOM 全屏时挂进全屏元素，否则看不到；Esc 只关提示，不退出全屏
 */
export function DanmakuLoginPrompt({ open, onClose, onLogin }: { open: boolean; onClose: () => void; onLogin: () => void }) {
  const { t } = useTranslation();
  useEffect(() => {
    if (!open) return;
    // 提示打开时播放器快捷键（空格、方向键、F 等）一律不生效；按钮的键盘激活是默认行为，不受影响
    const key = (e: KeyboardEvent) => {
      e.stopPropagation();
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [open, onClose]);
  if (!open) return null;
  return createPortal(
    <div data-danmaku-login="" role="dialog" aria-modal="true" aria-label={t("settings.account.title")} className="fixed inset-0 z-[75] flex items-center justify-center bg-black/50 p-6" onClick={onClose}>
      <div className="w-[min(360px,100%)] rounded-xl bg-[#232326] p-5 text-white shadow-pop" onClick={(e) => e.stopPropagation()}>
        <p className="text-[15px] leading-relaxed">{t("player.danmaku.loginPrompt")}</p>
        <div className="mt-5 flex justify-end gap-2">
          <button type="button" className="h-9 rounded-lg px-4 text-sm text-white/80 hover:bg-white/10" onClick={onClose}>
            {t("common.cancel")}
          </button>
          <button type="button" autoFocus className="h-9 rounded-lg bg-accent px-4 text-sm font-medium text-accent-fg" onClick={onLogin}>
            {t("player.danmaku.loginGo")}
          </button>
        </div>
      </div>
    </div>,
    document.fullscreenElement ?? document.body,
  );
}
