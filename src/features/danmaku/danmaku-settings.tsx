import type { CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import { AREAS, SIZES, useDanmakuPrefs } from "./danmaku-prefs";

/** 带刻度点的滑条：左侧填充主题色，白色圆形滑块 */
function StepSlider({ label, value, steps, display, dark, onChange }: { label: string; value: number; steps: number; display: string; dark?: boolean; onChange: (index: number) => void }) {
  const max = steps - 1;
  const fill = `calc(11px + ${value / max} * (100% - 22px))`;
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center justify-between">
        <span className={cn("text-[15px]", dark ? "text-white/90" : "text-fg")}>{label}</span>
        <span className={cn("text-sm tabular-nums", dark ? "text-white/80" : "text-fg-muted")}>{display}</span>
      </div>
      <div className="relative flex h-6 items-center">
        {max <= 8 &&
          Array.from({ length: steps }, (_, i) => (
            <span
              key={i}
              aria-hidden
              className={cn("pointer-events-none absolute top-1/2 z-[1] size-1.5 -translate-x-1/2 -translate-y-1/2 rounded-full", i <= value ? "bg-white" : dark ? "bg-white/70" : "bg-fg-muted/60")}
              style={{ left: `calc(11px + ${i / max} * (100% - 22px))` }}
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
          className={cn("danmaku-range w-full", dark && "danmaku-range-dark")}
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
 * dark 用于播放区内的深色面板，compact 用于桌面工具栏的悬浮菜单
 */
export function DanmakuSettings({ dark, compact, toggle = true }: { dark?: boolean; compact?: boolean; toggle?: boolean }) {
  const { t } = useTranslation();
  const prefs = useDanmakuPrefs();
  const area = Math.max(0, AREAS.indexOf(prefs.area as (typeof AREAS)[number]));
  const size = Math.max(0, SIZES.indexOf(prefs.size));
  const opacity = Math.round(prefs.opacity * 100);
  return (
    <div className={cn("flex flex-col gap-3 text-left", compact ? "w-72 p-3" : "py-1")}>
      {toggle && (
        <div className={cn("flex items-center justify-between rounded-xl px-4 py-3", dark ? "bg-white/[0.07]" : "bg-surface")}>
          <span className={cn("text-[15px]", dark ? "text-white/90" : "text-fg")}>{t("player.danmaku.show")}</span>
          <button
            role="switch"
            aria-checked={prefs.enabled}
            aria-label={t("player.danmaku.show")}
            className={cn("relative h-[26px] w-[46px] shrink-0 rounded-full transition-colors", prefs.enabled ? "bg-accent" : dark ? "bg-white/25" : "bg-border-strong")}
            onClick={() => prefs.set({ enabled: !prefs.enabled })}
          >
            <span className={cn("absolute top-[2px] left-[2px] size-[22px] rounded-full bg-white shadow-sm transition-transform", prefs.enabled && "translate-x-[20px]")} />
          </button>
        </div>
      )}
      <div className={cn("flex flex-col gap-5 rounded-xl px-4 py-4", dark ? "bg-white/[0.07]" : "bg-surface")}>
        <StepSlider
          dark={dark}
          label={t("player.danmaku.area")}
          value={area}
          steps={AREAS.length}
          display={`${Math.round((AREAS[area] ?? 1) * 100)}%`}
          onChange={(i) => prefs.set({ area: AREAS[i] ?? prefs.area })}
        />
        <StepSlider
          dark={dark}
          label={t("player.danmaku.opacity")}
          value={(opacity - OPACITY_MIN) / 5}
          steps={(100 - OPACITY_MIN) / 5 + 1}
          display={`${opacity}%`}
          onChange={(i) => prefs.set({ opacity: (OPACITY_MIN + i * 5) / 100 })}
        />
        <StepSlider
          dark={dark}
          label={t("player.danmaku.size")}
          value={size}
          steps={SIZES.length}
          display={t(`player.danmaku.sizes.${SIZES[size] ?? "normal"}`)}
          onChange={(i) => prefs.set({ size: SIZES[i] ?? prefs.size })}
        />
      </div>
    </div>
  );
}
