import type { CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import { useCloudStatus } from "../settings/account-section";
import { AREAS, SIZES, useDanmakuPrefs } from "./danmaku-prefs";

/** 带刻度点的滑条：左侧填充主题色，白色圆形滑块 */
function StepSlider({ label, value, steps, display, dark, small, onChange }: { label: string; value: number; steps: number; display: string; dark?: boolean; small?: boolean; onChange: (index: number) => void }) {
  const max = steps - 1;
  // 刻度与填充以滑块圆心为准：圆心距两端为滑块半径
  const r = small ? 6 : 11;
  const at = (x: number) => `calc(${r}px + ${x} * (100% - ${r * 2}px))`;
  const fill = at(value / max);
  return (
    <div className={cn("flex flex-col", small ? "gap-1" : "gap-2")}>
      <div className="flex items-center justify-between">
        <span className={cn(small ? "text-xs" : "text-[15px]", dark ? "text-white/90" : "text-fg")}>{label}</span>
        <span className={cn("tabular-nums", small ? "text-xs" : "text-sm", dark ? "text-white/80" : "text-fg-muted")}>{display}</span>
      </div>
      <div className={cn("relative flex items-center", small ? "h-4" : "h-6")}>
        {max <= 8 &&
          Array.from({ length: steps }, (_, i) => (
            <span
              key={i}
              aria-hidden
              className={cn("pointer-events-none absolute top-1/2 z-[1] -translate-x-1/2 -translate-y-1/2 rounded-full", small ? "size-1" : "size-1.5", i <= value ? "bg-white" : dark ? "bg-white/70" : "bg-fg-muted/60")}
              style={{ left: at(i / max) }}
            />
          ))}
        <input
          type="range"
          min={0}
          max={max}
          step={1}
          value={value}
          aria-label={label}
          aria-valuetext={display}
          className={cn("danmaku-range w-full", dark && "danmaku-range-dark", small && "danmaku-range-sm")}
          style={{ "--fill": fill } as CSSProperties}
          onChange={(e) => onChange(Number(e.currentTarget.value))}
        />
      </div>
    </div>
  );
}

const OPACITY_MIN = 20;

/**
 * 弹幕设置：显示区域、不透明度、字号（滑条卡片），desktop 等没有单独开关的地方另带「显示弹幕」。
 * 接入云服务但没登录时提示登录后才有弹幕。dark 用于播放区内的深色面板，compact 用于桌面工具栏的悬浮菜单（小字号、不分卡片）
 */
export function DanmakuSettings({ dark, compact, toggle = true }: { dark?: boolean; compact?: boolean; toggle?: boolean }) {
  const { t } = useTranslation();
  const prefs = useDanmakuPrefs();
  const cloud = useCloudStatus().data;
  const area = Math.max(0, AREAS.indexOf(prefs.area as (typeof AREAS)[number]));
  const size = Math.max(0, SIZES.indexOf(prefs.size));
  const opacity = Math.round(prefs.opacity * 100);
  return (
    <div className={cn("flex flex-col text-left", compact ? "w-52 gap-3 px-3 py-2.5" : "gap-3 py-1")}>
      {toggle && (
        <div className={cn("flex items-center justify-between", !compact && "rounded-xl px-4 py-3", !compact && (dark ? "bg-white/[0.07]" : "bg-surface"))}>
          <span className={cn(compact ? "text-xs" : "text-[15px]", dark ? "text-white/90" : "text-fg")}>{t("player.danmaku.show")}</span>
          <button
            role="switch"
            aria-checked={prefs.enabled}
            aria-label={t("player.danmaku.show")}
            className={cn("relative shrink-0 rounded-full transition-colors", compact ? "h-4 w-7" : "h-[26px] w-[46px]", prefs.enabled ? "bg-accent" : dark ? "bg-white/25" : "bg-border-strong")}
            onClick={() => prefs.set({ enabled: !prefs.enabled })}
          >
            <span
              className={cn(
                "absolute top-[2px] left-[2px] rounded-full bg-white shadow-sm transition-transform",
                compact ? "size-3" : "size-[22px]",
                prefs.enabled && (compact ? "translate-x-3" : "translate-x-[20px]"),
              )}
            />
          </button>
        </div>
      )}
      <div className={cn("flex flex-col", compact ? "gap-2.5" : "gap-5 rounded-xl px-4 py-4", !compact && (dark ? "bg-white/[0.07]" : "bg-surface"))}>
        <StepSlider
          dark={dark}
          small={compact}
          label={t("player.danmaku.area")}
          value={area}
          steps={AREAS.length}
          display={`${Math.round((AREAS[area] ?? 1) * 100)}%`}
          onChange={(i) => prefs.set({ area: AREAS[i] ?? prefs.area })}
        />
        <StepSlider
          dark={dark}
          small={compact}
          label={t("player.danmaku.opacity")}
          value={(opacity - OPACITY_MIN) / 5}
          steps={(100 - OPACITY_MIN) / 5 + 1}
          display={`${opacity}%`}
          onChange={(i) => prefs.set({ opacity: (OPACITY_MIN + i * 5) / 100 })}
        />
        <StepSlider
          dark={dark}
          small={compact}
          label={t("player.danmaku.size")}
          value={size}
          steps={SIZES.length}
          display={t(`player.danmaku.sizes.${SIZES[size] ?? "normal"}`)}
          onChange={(i) => prefs.set({ size: SIZES[i] ?? prefs.size })}
        />
      </div>
      {cloud?.available && !cloud.account && (
        <p data-danmaku-guest="" className={cn("px-1 leading-snug", compact ? "text-[11px]" : "text-xs", dark ? "text-white/80" : "text-fg")}>
          {t("player.danmaku.guestHint")}
        </p>
      )}
      <p className={cn("px-1 leading-snug", compact ? "text-[11px]" : "text-xs", dark ? "text-white/50" : "text-fg-muted")}>{t("player.danmaku.attribution")}</p>
    </div>
  );
}
