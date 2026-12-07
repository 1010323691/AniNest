import { useEffect, useRef, type ReactNode } from "react";
import { Check } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";

/** 集卡右上角标：已下载 / 新 / 未播出 / 未下载 */
export type EpisodeBadge = "downloaded" | "new" | "unaired" | "missing" | null;

const badgeClass: Record<Exclude<EpisodeBadge, null>, string> = {
  downloaded: "bg-success text-white",
  new: "bg-accent text-accent-fg",
  unaired: "bg-[#2f9bd9] text-white",
  missing: "bg-fg-subtle/60 text-white",
};

/**
 * 手机端集卡：两行（第 N 集 / 标题），右上角标表示状态，右下对勾表示看完，正在播放的一集高亮并显示进度。
 * 横滑条里定宽 118px，抽屉网格里撑满列宽。
 */
export function EpisodeCard({
  n,
  title,
  badge,
  watched,
  playing,
  progress,
  dim,
  onClick,
  className,
}: {
  n: ReactNode;
  title?: ReactNode;
  badge?: EpisodeBadge;
  watched?: boolean;
  /** 当前正在播放 / 下一集要播的这一集 */
  playing?: boolean;
  /** 0–1 的观看进度，只在 playing 时显示 */
  progress?: number;
  /** 未播出、不可播放：文字变淡 */
  dim?: boolean;
  onClick?: () => void;
  className?: string;
}) {
  const { t } = useTranslation();
  return (
    <button
      type="button"
      onClick={onClick}
      data-playing={playing || undefined}
      className={cn(
        "relative flex h-[62px] min-w-0 flex-col justify-center gap-0.5 overflow-hidden rounded-lg bg-surface-3/70 px-2.5 text-left transition-colors active:bg-surface-3",
        playing && "bg-accent-soft ring-1 ring-accent/35 ring-inset",
        className,
      )}
    >
      {badge && (
        <span className={cn("absolute top-0 right-0 flex h-4 items-center rounded-bl-md px-1.5 text-[10px] leading-none font-medium", badgeClass[badge])}>
          {t(`episodeBadge.${badge}`)}
        </span>
      )}
      <span className={cn("flex items-center gap-1 truncate pr-9 text-sm font-medium", playing ? "text-accent" : dim ? "text-fg-subtle" : "text-fg")}>
        {playing && <PlayingBars />}
        {typeof n === "number" ? t("anime.episodeN", { n }) : n}
      </span>
      {title && <span className={cn("truncate pr-4 text-xs", playing ? "text-accent" : dim ? "text-fg-subtle" : "text-fg-muted")}>{title}</span>}
      {watched && !playing && <Check aria-label={t("episodeBadge.watched")} className="absolute right-2 bottom-1.5 size-3.5 text-success" />}
      {playing && progress != null && progress > 0 && (
        <span aria-hidden className="absolute right-8 bottom-1 left-2.5 h-0.5 overflow-hidden rounded-full bg-accent/15">
          <span className="block h-full rounded-full bg-accent" style={{ width: `${Math.min(1, progress) * 100}%` }} />
        </span>
      )}
    </button>
  );
}

function PlayingBars() {
  return (
    <span aria-hidden className="flex h-3 shrink-0 items-end gap-[2px]">
      <span className="h-1.5 w-[2px] rounded-full bg-current" />
      <span className="h-3 w-[2px] rounded-full bg-current" />
      <span className="h-2 w-[2px] rounded-full bg-current" />
    </span>
  );
}

/** 横滑集卡条：首次出现时把正在播放的一集滚到视野中间 */
export function EpisodeStrip({ children, className }: { children: ReactNode; className?: string }) {
  const row = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = row.current;
    const cur = el?.querySelector<HTMLElement>("[data-playing]");
    if (el && cur) el.scrollLeft = cur.offsetLeft - (el.clientWidth - cur.offsetWidth) / 2;
  }, []);
  return (
    <div ref={row} className={cn("no-scrollbar -mx-3 flex gap-2 overflow-x-auto px-3 [&>*]:w-[118px] [&>*]:shrink-0", className)}>
      {children}
    </div>
  );
}

/** 抽屉里的两列集卡网格 */
export function EpisodeCardGrid({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cn("grid grid-cols-2 gap-2.5", className)}>{children}</div>;
}

/** 集数分段（超过 24 集时按 12 集一段）：返回 [起, 止] 列表 */
export function episodeRanges(total: number, size = 12): [number, number][] {
  if (total <= 24) return [];
  const out: [number, number][] = [];
  for (let i = 0; i < total; i += size) out.push([i, Math.min(total, i + size)]);
  return out;
}
