import { Outlet, useLocation } from "react-router";
import { useIsMobile } from "@/hooks/useMedia";
import { Sidebar } from "./sidebar";
import { TitleBar } from "./title-bar";
import { MobileTabBar } from "./mobile-tab-bar";

/** 手机端隐藏底部 Tab 的二级页：返回顶栏 + 底部主操作栏占据底部 */
const isSecondary = (pathname: string) => pathname.startsWith("/anime/") || pathname.startsWith("/library/item") || pathname.startsWith("/settings/");

export function AppShell() {
  const { pathname } = useLocation();
  const mobile = useIsMobile();

  if (mobile) {
    const secondary = isSecondary(pathname);
    return (
      <div className="flex h-full flex-col pt-[env(safe-area-inset-top)]" data-mobile-shell="">
        <main className="flex min-h-0 flex-1 flex-col">
          <div key={pathname} className="min-h-0 flex-1 animate-fade-in">
            <Outlet />
          </div>
        </main>
        {!secondary && <MobileTabBar />}
      </div>
    );
  }

  return (
    <div className="flex h-full">
      <Sidebar />
      <main className="flex min-w-0 flex-1 flex-col">
        <TitleBar />
        {/* key 使切换页面时触发进入动效 */}
        <div key={pathname} className="min-h-0 flex-1 animate-fade-in">
          <Outlet />
        </div>
      </main>
    </div>
  );
}
