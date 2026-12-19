import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { Baseline, Check, Send } from "lucide-react";
import { create } from "zustand";
import { cn } from "@/lib/utils";
import { isAndroid } from "@/services/runtime";
import type { DanmakuMode } from "./danmaku-layout";
import { useDanmakuPrefs } from "./danmaku-prefs";

export const DANMAKU_COLORS = [0xffffff, 0xe33232, 0xfff23f, 0x3f9c4c, 0x4ea2ec, 0xd12e8c, 0xa5c83f, 0x162f73, 0xedaa45, 0x6b3a86, 0x95c4d3, 0x8f7a3c] as const;
const MODES: { mode: DanmakuMode; key: "scroll" | "top" | "bottom" }[] = [
  { mode: 1, key: "scroll" },
  { mode: 5, key: "top" },
  { mode: 4, key: "bottom" },
];

/** 本次打开应用里上一条弹幕的样式，下次发送沿用 */
const useComposeStyle = create<{ mode: DanmakuMode; color: number }>(() => ({ mode: 1, color: 0xffffff }));

const hex = (c: number) => `#${c.toString(16).padStart(6, "0")}`;

declare global {
  interface Window {
    /** Android 独立版：键盘盖住的底部高度（CSS px），由 MainActivity 写入 */
    __aniIme?: number;
  }
  interface Navigator {
    /** Chromium 的 VirtualKeyboard API（Safari 没有） */
    virtualKeyboard?: EventTarget & { overlaysContent: boolean; readonly boundingRect: DOMRect };
  }
}

/**
 * 软键盘挡住的高度。键盘一律叠在页面上，不挤压页面：
 * - Chromium 浏览器用 VirtualKeyboard API 让键盘覆盖内容、直接报告键盘位置（全屏时可视视口不随键盘变小，只能靠它）；
 * - Safari 按可视视口算，页面被推动由 usePinnedPage 复位；
 * - Android 独立版的 WebView 不随键盘缩小（原生视频位置不动），由宿主通过 ani-ime 事件告知
 */
function useKeyboardInset(active: boolean) {
  const [inset, setInset] = useState(0);
  useEffect(() => {
    if (!active) return;
    const vv = window.visualViewport;
    // Android 独立版的键盘高度由宿主扣除导航栏后给出；WebView 也有 VirtualKeyboard API，但报的是未扣导航栏的原始高度
    const vk = isAndroid ? undefined : navigator.virtualKeyboard;
    const overlaid = vk?.overlaysContent;
    if (vk) vk.overlaysContent = true;
    const read = () => {
      const viewport = vv ? window.innerHeight - vv.height - vv.offsetTop : 0;
      const keyboard = vk ? vk.boundingRect.height : 0;
      setInset(Math.max(0, Math.round(viewport), Math.round(keyboard), window.__aniIme ?? 0));
    };
    read();
    vv?.addEventListener("resize", read);
    vv?.addEventListener("scroll", read);
    vk?.addEventListener("geometrychange", read);
    window.addEventListener("ani-ime", read);
    return () => {
      vv?.removeEventListener("resize", read);
      vv?.removeEventListener("scroll", read);
      vk?.removeEventListener("geometrychange", read);
      window.removeEventListener("ani-ime", read);
      if (vk && overlaid !== undefined) vk.overlaysContent = overlaid;
      setInset(0);
    };
  }, [active]);
  return inset;
}

/**
 * 键盘弹出时 iOS（以及不支持 VirtualKeyboard API 的浏览器）会把整个页面往上推，好让底部的输入框露出来（body 不滚动也一样），播放器会被推出屏幕。
 * 输入条打开期间把页面钉在原位，键盘直接盖在页面上，输入条由 useKeyboardInset 放到键盘上方
 */
function usePinnedPage(active: boolean) {
  useEffect(() => {
    if (!active) return;
    const vv = window.visualViewport;
    // 文档本身从不滚动（body overflow: hidden），钉回顶部，与全局的 installDocumentPin 目标一致
    const pin = () => {
      if (window.scrollX !== 0 || window.scrollY !== 0) window.scrollTo(0, 0);
    };
    window.addEventListener("scroll", pin);
    vv?.addEventListener("scroll", pin);
    vv?.addEventListener("resize", pin);
    return () => {
      window.removeEventListener("scroll", pin);
      vv?.removeEventListener("scroll", pin);
      vv?.removeEventListener("resize", pin);
      pin();
    };
  }, [active]);
}

/** 「弹」字图标：小电视外框，右下角的角标表示开（勾）、关（叉）或设置（齿轮） */
export function DanmakuIcon({ badge, className }: { badge: "on" | "off" | "settings"; className?: string }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.7} strokeLinecap="round" strokeLinejoin="round" aria-hidden className={className}>
      <path d="M8 2.5 9.8 5M15 2.5 13.2 5" />
      <path d="M15.5 19.5H5.5a3 3 0 0 1-3-3V8a3 3 0 0 1 3-3h12a3 3 0 0 1 3 3v5" />
      <text x="11.2" y="15.6" textAnchor="middle" fontSize="9.5" fontWeight="700" fill="currentColor" stroke="none">弹</text>
      {badge === "on" && <path d="m16.5 19 2 2 3.8-4.2" className="text-accent" stroke="currentColor" strokeWidth={2} />}
      {badge === "off" && <path d="m17 16.5 4.5 4.5M21.5 16.5 17 21" strokeWidth={1.9} />}
      {badge === "settings" && (
        <g strokeWidth={1.5}>
          <circle cx="19" cy="18.8" r="1.4" />
          <path d="M19 15.2v1.2M19 21.2v1.2M15.4 18.8h1.2M21.4 18.8h1.2M16.5 16.3l.8.8M20.7 20.5l.8.8M16.5 21.3l.8-.8M20.7 17.1l.8-.8" />
        </g>
      )}
    </svg>
  );
}

/** 类型选项的小图标：滚动、置顶、置底 */
function ModeIcon({ mode }: { mode: DanmakuMode }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.7} strokeLinecap="round" aria-hidden className="size-6">
      <rect x="3" y="4.5" width="18" height="15" rx="3" />
      {mode === 1 && <path d="M7 10h1M10.5 10H17M7 14h6" />}
      {mode === 5 && <path d="M9 8.5h6" />}
      {mode === 4 && <path d="M9 15.5h6" />}
    </svg>
  );
}

/**
 * 手机发弹幕的输入条：贴在屏幕底部（键盘弹出时在键盘上方），点「A」收起键盘、选类型和颜色。
 * 按设备真实方向显示，不跟随网页全屏的旋转，输入时与系统键盘方向一致。
 */
export function DanmakuComposer({ open, onClose, onSend }: { open: boolean; onClose: () => void; onSend: (text: string, mode: DanmakuMode, color: number) => Promise<boolean> }) {
  const { t } = useTranslation();
  const style = useComposeStyle();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [styling, setStyling] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const inset = useKeyboardInset(open);
  usePinnedPage(open);

  useEffect(() => {
    if (!open) return;
    setStyling(false);
    input.current?.focus({ preventScroll: true });
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // 只关闭输入条，不退出全屏
      e.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [open, onClose]);

  if (!open) return null;
  const submit = async () => {
    const value = text.trim();
    if (!value || busy) return;
    setBusy(true);
    const ok = await onSend(value, style.mode, style.color);
    setBusy(false);
    if (ok) {
      setText("");
      input.current?.blur();
      onClose();
    }
  };
  const option = (on: boolean) => cn("flex items-center gap-2.5 text-[15px]", on ? "text-accent" : "text-white/85");
  const optionBox = (on: boolean) => cn("flex h-9 w-11 items-center justify-center rounded-lg border-2", on ? "border-accent" : "border-white/45");

  // DOM 全屏时页面上只显示全屏元素，挂进它里面；全屏元素本身不旋转
  return createPortal(
    <div data-danmaku-composer="" className="fixed inset-0 z-[70] flex flex-col" style={{ paddingBottom: inset }}>
      <button aria-label={t("common.cancel")} className="min-h-0 flex-1 cursor-default" onClick={onClose} />
      <div className="bg-[#18181a] pr-[env(safe-area-inset-right)] pl-[env(safe-area-inset-left)] text-white">
        <form
          className="flex items-center gap-3 bg-[#2a2a2d] px-4 py-2"
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          <button
            type="button"
            aria-label={t("player.danmaku.style")}
            aria-expanded={styling}
            className="flex size-10 shrink-0 items-center justify-center text-accent [&_svg]:size-7"
            onClick={() => {
              if (styling) {
                setStyling(false);
                input.current?.focus();
              } else {
                input.current?.blur();
                setStyling(true);
              }
            }}
          >
            <Baseline strokeWidth={1.6} />
          </button>
          <input
            ref={input}
            value={text}
            maxLength={100}
            enterKeyHint="send"
            aria-label={t("player.danmaku.input")}
            placeholder={t("player.danmaku.placeholder")}
            className="h-10 min-w-0 flex-1 rounded-full bg-white px-4 text-[15px] text-neutral-900 caret-accent outline-none placeholder:text-neutral-400"
            onFocus={() => setStyling(false)}
            onChange={(e) => setText(e.currentTarget.value)}
          />
          <button
            type="submit"
            aria-label={t("player.danmaku.send")}
            disabled={!text.trim() || busy}
            className="flex size-10 shrink-0 items-center justify-center text-white disabled:text-white/70 [&_svg]:size-6"
          >
            <Send strokeWidth={1.6} className="rotate-45" />
          </button>
        </form>
        {styling && (
          <div className="flex flex-col gap-6 px-5 pt-5 pb-[max(1.25rem,env(safe-area-inset-bottom))]">
            <div className="flex items-center gap-8">
              <span className="w-[4.5rem] shrink-0 text-[15px] text-white/65">{t("player.danmaku.type")}</span>
              <div className="flex flex-wrap gap-x-9 gap-y-3" role="radiogroup" aria-label={t("player.danmaku.type")}>
                {MODES.map((m) => (
                  <button key={m.mode} type="button" role="radio" aria-checked={style.mode === m.mode} className={option(style.mode === m.mode)} onClick={() => useComposeStyle.setState({ mode: m.mode })}>
                    <span className={optionBox(style.mode === m.mode)}>
                      <ModeIcon mode={m.mode} />
                    </span>
                    {t(`player.danmaku.modes.${m.key}`)}
                  </button>
                ))}
              </div>
            </div>
            <div className="flex items-center gap-8">
              <span className="w-[4.5rem] shrink-0 text-[15px] text-white/65">{t("player.danmaku.color")}</span>
              <div className="flex flex-wrap gap-x-5 gap-y-3" role="radiogroup" aria-label={t("player.danmaku.color")}>
                {DANMAKU_COLORS.map((c) => (
                  <button
                    key={c}
                    type="button"
                    role="radio"
                    aria-checked={style.color === c}
                    aria-label={hex(c)}
                    className="relative h-9 w-10 rounded-lg border-2 border-[#3a3a3d]"
                    style={{ backgroundColor: hex(c) }}
                    onClick={() => useComposeStyle.setState({ color: c })}
                  >
                    {style.color === c && (
                      <span className="absolute -right-1.5 -bottom-1.5 flex size-[18px] items-center justify-center rounded-full border-2 border-[#18181a] bg-accent text-white">
                        <Check className="size-2.5" strokeWidth={4} />
                      </span>
                    )}
                  </button>
                ))}
              </div>
            </div>
          </div>
        )}
      </div>
    </div>,
    document.fullscreenElement ?? document.body,
  );
}

/** 弹幕开关：「弹」字图标，开着带勾，关着带叉 */
export function DanmakuToggle({ className }: { className?: string }) {
  const { t } = useTranslation();
  const prefs = useDanmakuPrefs();
  return (
    <button aria-label={t("player.danmaku.show")} aria-pressed={prefs.enabled} className={className} onClick={() => prefs.set({ enabled: !prefs.enabled })}>
      <DanmakuIcon badge={prefs.enabled ? "on" : "off"} />
    </button>
  );
}
