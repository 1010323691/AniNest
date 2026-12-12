import { useState } from "react";
import { useTranslation } from "react-i18next";
import { CalendarDays, Compass, Download, Library, Search, Settings, type LucideIcon } from "lucide-react";
import wordmark from "@/assets/wordmark.png";
import { WindowButtons } from "@/app/layout/title-bar";
import { isDesktopShell } from "@/services/runtime";

const NAV: { to: string; key: "discovery" | "schedule" | "download" | "library"; icon: LucideIcon }[] = [
  { to: "/discovery", key: "discovery", icon: Compass },
  { to: "/schedule", key: "schedule", icon: CalendarDays },
  { to: "/download", key: "download", icon: Download },
  { to: "/library", key: "library", icon: Library },
];

/**
 * 播放页顶栏，版式照 B 站顶栏：64px 高、左右各 24px 内边距；左侧字标 + 主导航，中间搜索框（最宽 500px、40px 高），右侧图标在上文字在下的入口。
 * 播放页是盖在路由之上的浮层，点导航或搜索时先关掉播放页再跳转。
 * 桌面版窗口没有系统标题栏：顶栏空白处可拖动窗口，最右侧放窗口按钮（贴顶，与主界面标题栏同高）。
 */
export function PlayerHeader({ onNavigate }: { onNavigate: (to: string) => void }) {
  const { t } = useTranslation();
  const [q, setQ] = useState("");
  const submit = () => {
    const k = q.trim();
    onNavigate(k ? `/discovery?q=${encodeURIComponent(k)}` : "/discovery");
  };

  // 三栏网格：两侧等宽 1fr，搜索框落在整页正中；窗口窄到左侧导航放不下时，左栏按内容撑开，搜索框顺势右移而不重叠。手机上改回横排
  // 搜索框宽度随窗口伸缩：1440 宽约 400px，1600 及以上封顶 560px，最窄 240px
  return (
    <header data-tauri-drag-region={isDesktopShell || undefined} className="sticky top-0 z-20 grid h-16 min-w-0 shrink-0 grid-cols-[1fr_auto_1fr] items-center gap-6 bg-surface px-6 shadow-[0_1px_0_var(--color-border)] max-sm:flex max-sm:gap-3 max-sm:px-4">
      <nav aria-label="Main" className="flex shrink-0 items-center justify-self-start">
        <button aria-label={t("nav.discovery")} className="group mr-4 flex h-16 shrink-0 cursor-pointer items-center focus-visible:outline-none" onClick={() => onNavigate("/discovery")}>
          <img src={wordmark} alt="AniNest" draggable={false} className="h-[30px] w-auto rounded-md transition-[transform,filter] duration-200 ease-out group-hover:scale-[1.04] group-hover:brightness-110 group-active:scale-100 group-focus-visible:outline-2 group-focus-visible:outline-offset-4 group-focus-visible:outline-accent max-sm:h-6" />
        </button>
        {NAV.map(({ to, key, icon: Icon }) => (
          <button
            key={key}
            className="group flex h-16 shrink-0 cursor-pointer items-center px-0.5 text-sm text-fg focus-visible:outline-none max-sm:hidden"
            title={t(`nav.${key}`)}
            onClick={() => onNavigate(to)}
          >
            {/* 悬停给内层一块圆角浅底，文字变主题色；命中区仍是整列 64px 高，按下时轻微回缩 */}
            <span className="flex h-9 items-center gap-1.5 rounded-lg px-3 transition-[background-color,color,transform] duration-150 group-hover:bg-accent-soft group-hover:text-accent group-active:scale-95 group-focus-visible:outline-2 group-focus-visible:outline-accent max-xl:px-2.5">
              <Icon className="size-[18px] lg:hidden" />
              <span className="max-lg:hidden">{t(`nav.${key}`)}</span>
            </span>
          </button>
        ))}
      </nav>

      <form
        role="search"
        className="flex h-10 w-[clamp(240px,100vw_-_1040px,560px)] items-center rounded-lg border border-border bg-surface-3 pr-1 pl-4 transition-colors duration-300 hover:bg-surface focus-within:border-border-strong focus-within:bg-surface max-sm:w-auto max-sm:min-w-0 max-sm:flex-1"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <input
          type="search"
          value={q}
          onChange={(e) => setQ(e.target.value)}
          placeholder={t("discovery.searchPlaceholder")}
          aria-label={t("discovery.searchPlaceholder")}
          className="h-full min-w-0 flex-1 bg-transparent text-sm text-fg placeholder:text-fg-subtle focus:outline-none [&::-webkit-search-cancel-button]:hidden"
        />
        <button type="submit" aria-label={t("discovery.searchPlaceholder")} className="flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-md text-fg transition-colors hover:bg-surface-3">
          <Search className="size-[18px]" />
        </button>
      </form>

      <div data-tauri-drag-region={isDesktopShell || undefined} className="flex h-full shrink-0 items-center justify-self-end">
        <HeaderEntry icon={Settings} label={t("nav.settings")} onClick={() => onNavigate("/settings")} />
        {isDesktopShell && <WindowButtons className="-mr-6 ml-3 h-10 self-start" />}
      </div>
    </header>
  );
}

function HeaderEntry({ icon: Icon, label, onClick }: { icon: LucideIcon; label: string; onClick: () => void }) {
  return (
    <button className="group flex h-16 cursor-pointer items-center focus-visible:outline-none" onClick={onClick}>
      <span className="flex h-12 min-w-[52px] flex-col items-center justify-center gap-0.5 rounded-lg px-2 text-xs text-fg-muted transition-[background-color,color,transform] duration-150 group-hover:bg-accent-soft group-hover:text-accent group-active:scale-95 group-focus-visible:outline-2 group-focus-visible:outline-accent">
        <Icon className="size-5 transition-transform duration-300 ease-out group-hover:rotate-45" strokeWidth={1.8} />
        <span>{label}</span>
      </span>
    </button>
  );
}
