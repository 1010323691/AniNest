import { isAndroid } from "@/services/runtime";
import { NavLink } from "react-router";
import { useTranslation } from "react-i18next";
import { useQuery } from "@tanstack/react-query";
import { CalendarDays, Compass, Download, Library, Settings, type LucideIcon } from "lucide-react";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { useUpdateStore } from "@/features/updater/update-store";
import { cn } from "@/lib/utils";

type TabKey = "discovery" | "schedule" | "download" | "library" | "settings";

const tabs: { to: string; key: TabKey; icon: LucideIcon }[] = [
  { to: "/discovery", key: "discovery", icon: Compass },
  { to: "/schedule", key: "schedule", icon: CalendarDays },
  { to: "/download", key: "download", icon: Download },
  { to: "/library", key: "library", icon: Library },
  { to: "/settings", key: "settings", icon: Settings },
];

/** 下载 Tab 角标：进行中的任务数（下载中、排队、暂停、出错），不含做种与已完成 */
function useActiveDownloads(): number {
  const { data } = useQuery({ queryKey: queryKeys.downloads, queryFn: ipc.getDownloads, enabled: !isAndroid, refetchInterval: 5000 });
  return data?.tasks.filter((t) => t.state !== "completed" && t.state !== "seeding" && !t.superseded).length ?? 0;
}

/** 手机端底部 Tab 栏：与侧栏一一对应，高 56px + 底部安全区 */
export function MobileTabBar() {
  const { t } = useTranslation();
  const active = useActiveDownloads();
  const hasUpdate = useUpdateStore((s) => !!s.info);

  return (
    <nav
      aria-label="Main"
      className="fixed inset-x-0 bottom-0 z-40 flex border-t border-border bg-surface/95 pb-[env(safe-area-inset-bottom)] backdrop-blur-xl"
    >
      {tabs.filter(tab => !isAndroid || tab.key !== "download").map(({ to, key, icon: Icon }) => (
        <NavLink
          key={key}
          to={to}
          className={({ isActive }) =>
            cn("relative flex h-14 flex-1 flex-col items-center justify-center gap-0.5 text-xs transition-colors active:scale-95", isActive ? "font-semibold text-accent" : "text-fg-muted")
          }
        >
          {({ isActive }) => (
            <>
              <span className="relative">
                <Icon className="size-6" strokeWidth={isActive ? 2.1 : 1.8} />
                {key === "download" && active > 0 && (
                  <span className="absolute -top-1.5 left-3.5 box-content flex h-[17px] min-w-[17px] items-center justify-center rounded-full border-[1.5px] border-surface bg-accent px-1 text-[11px] leading-none font-semibold text-accent-fg tabular-nums">
                    {active > 99 ? "99+" : active}
                  </span>
                )}
                {key === "settings" && hasUpdate && <span aria-hidden className="absolute -top-0.5 -right-1 box-content size-2 rounded-full border-[1.5px] border-surface bg-accent" />}
              </span>
              <span>{t(`nav.${key}`)}</span>
            </>
          )}
        </NavLink>
      ))}
    </nav>
  );
}
