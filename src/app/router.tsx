import { isAndroid } from "@/services/runtime";
import { createHashRouter, Navigate } from "react-router";
import { AppShell } from "./layout/app-shell";
import { DiscoveryPage } from "@/features/discovery/discovery-page";
import { SchedulePage } from "@/features/schedule/schedule-page";
import { DownloadPage } from "@/features/download/download-page";
import { LibraryPage } from "@/features/library/library-page";
import { SettingsPage } from "@/features/settings/settings-page";
import { AnimePage } from "@/features/anime/anime-page";
import { LibraryItemPage } from "@/features/library/library-item-page";

export const router = createHashRouter([
  {
    element: <AppShell />,
    children: [
      { index: true, element: <Navigate to="/discovery" replace /> },
      { path: "discovery", element: <DiscoveryPage /> },
      { path: "schedule", element: <SchedulePage /> },
      // 追番页已并入「我的番剧」，旧地址跳过去
      { path: "subscription", element: <Navigate to="/library" replace /> },
      { path: "download", element: isAndroid ? <Navigate to="/library" replace /> : <DownloadPage /> },
      { path: "library", element: <LibraryPage /> },
      { path: "settings", element: <SettingsPage /> },
      // 手机设置的二级页；PC 访问时回到设置首页
      { path: "settings/:section", element: <SettingsPage /> },
      { path: "anime/:id", element: <AnimePage /> },
      { path: "library/item", element: <LibraryItemPage /> },
      { path: "*", element: <Navigate to="/discovery" replace /> },
    ],
  },
]);
