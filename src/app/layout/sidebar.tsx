import { NavLink } from "react-router";
import { useTranslation } from "react-i18next";
import { CalendarDays, Compass, Download, Library, PanelLeftClose, PanelLeftOpen, Server, Settings, type LucideIcon } from "lucide-react";
import { LogoMark } from "@/components/logo";
import wordmark from "@/assets/wordmark.png";
import { Tooltip } from "@/components/ui/tooltip";
import { useUiStore } from "@/stores/ui";
import { cn } from "@/lib/utils";
import { UpdateEntry } from "@/features/updater/update-entry";
import { useRuntimeContext } from "@/services/runtime";
import { useIsTabletTouch } from "@/hooks/useMedia";

type NavKey = "discovery" | "schedule" | "download" | "library" | "settings";

const primary: { to: string; key: NavKey; icon: LucideIcon }[] = [
  { to: "/discovery", key: "discovery", icon: Compass },
  { to: "/schedule", key: "schedule", icon: CalendarDays },
  { to: "/download", key: "download", icon: Download },
  { to: "/library", key: "library", icon: Library },
];

function NavItem({ to, label, icon: Icon, collapsed }: { to: string; label: string; icon: LucideIcon; collapsed: boolean }) {
  const link = (
    <NavLink
      to={to}
      aria-label={collapsed ? label : undefined}
      className={({ isActive }) =>
        cn(
          // 悬停用顶栏同款的浅粉底 + 粉字，一眼看出指向哪项；按下轻微收缩。当前页保持灰底不变
          "group relative flex h-10 items-center gap-3 rounded-lg px-3 text-[14px] transition-[color,background-color,transform] duration-100 active:scale-[0.98]",
          collapsed && "justify-center px-0",
          isActive ? "bg-surface-3 font-medium text-fg" : "text-fg-muted hover:bg-accent-soft hover:text-accent",
        )
      }
    >
      {({ isActive }) => (
        <>
          <span
            aria-hidden
            className={cn(
              "absolute top-1/2 left-0 h-4 w-[3px] -translate-y-1/2 rounded-full bg-accent transition-opacity duration-150",
              isActive ? "opacity-100" : "opacity-0",
            )}
          />
          <Icon className={cn("size-[18px] shrink-0", isActive && "text-accent")} strokeWidth={isActive ? 2.1 : 1.8} />
          {!collapsed && <span className="truncate">{label}</span>}
        </>
      )}
    </NavLink>
  );
  return collapsed ? <Tooltip content={label}>{link}</Tooltip> : link;
}

export function Sidebar() {
  const { t } = useTranslation();
  const { sidebarCollapsed, sidebarTouched, setSidebarCollapsed } = useUiStore();
  // 平板竖屏默认收起侧栏，给内容让出宽度；用户手动展开或收起后按用户的选择
  const tablet = useIsTabletTouch();
  const collapsed = sidebarTouched ? sidebarCollapsed : sidebarCollapsed || tablet;
  const toggleSidebar = () => setSidebarCollapsed(!collapsed);
  const ctx = useRuntimeContext();
  const remoteLabel = ctx.mode === "remote" ? (ctx.activeProfile?.name ?? t("mode.remoteShort")) : null;
  const remoteConnected = ctx.connectionState?.state === "connected";

  return (
    <aside
      className={cn(
        "flex h-full shrink-0 flex-col border-r border-border bg-surface transition-[width] duration-200 ease-out",
        collapsed ? "w-[68px]" : "w-[224px]",
      )}
    >
      <div data-tauri-drag-region className={cn("flex h-16 shrink-0 items-center gap-2.5 px-5", collapsed && "justify-center px-0")}>
        <LogoMark className="pointer-events-none size-8 shrink-0" />
        {!collapsed && (
          <img src={wordmark} alt={t("app.name")} draggable={false} className="pointer-events-none h-6 w-auto" />
        )}
      </div>

      <nav aria-label="Main" className="flex flex-1 flex-col gap-1 px-3 pt-2">
        {primary.map((item) => (
          <NavItem key={item.key} to={item.to} label={t(`nav.${item.key}`)} icon={item.icon} collapsed={collapsed} />
        ))}
      </nav>

      <div className="flex flex-col gap-1 border-t border-border px-3 py-3">
        {remoteLabel && (
          <Tooltip content={t("mode.sidebarTooltip", { name: remoteLabel, url: ctx.activeProfile?.url ?? "" })}>
            <NavLink
              to="/settings"
              className={cn(
                "flex h-9 items-center gap-2.5 rounded-lg bg-surface-2 px-3 text-[12px] text-fg-muted transition-colors hover:bg-surface-3",
                collapsed && "justify-center px-0",
              )}
            >
              <span className="relative flex shrink-0">
                <Server className="size-4 text-accent" />
                <span
                  aria-hidden
                  className={cn(
                    "absolute -right-0.5 -bottom-0.5 size-2 rounded-full ring-2 ring-surface-2",
                    remoteConnected ? "bg-mint" : "bg-warning",
                  )}
                />
              </span>
              {!collapsed && <span className="truncate font-medium">{remoteLabel}</span>}
            </NavLink>
          </Tooltip>
        )}
        <UpdateEntry collapsed={collapsed} />
        <NavItem to="/settings" label={t("nav.settings")} icon={Settings} collapsed={collapsed} />
        <button
          onClick={toggleSidebar}
          aria-label={collapsed ? t("nav.expand") : t("nav.collapse")}
          className={cn(
            "group flex h-10 cursor-pointer items-center gap-3 rounded-lg px-3 text-[14px] text-fg-subtle transition-[color,background-color,transform] duration-100 hover:bg-accent-soft hover:text-accent active:scale-[0.98]",
            collapsed && "justify-center px-0",
          )}
        >
          {collapsed ? <PanelLeftOpen className="size-[18px]" strokeWidth={1.8} /> : <PanelLeftClose className="size-[18px]" strokeWidth={1.8} />}
          {!collapsed && <span>{t("nav.collapse")}</span>}
        </button>
      </div>
    </aside>
  );
}
