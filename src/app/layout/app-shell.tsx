import { Outlet, useLocation } from "react-router";
import { Sidebar } from "./sidebar";
import { TitleBar } from "./title-bar";

export function AppShell() {
  const { pathname } = useLocation();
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
