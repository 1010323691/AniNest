import { createHashRouter, Navigate } from "react-router";
import { AppShell } from "./layout/app-shell";
import { DiscoveryPage } from "@/features/discovery/discovery-page";
import { SchedulePage } from "@/features/schedule/schedule-page";
import { SubscriptionPage } from "@/features/subscription/subscription-page";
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
      { path: "subscription", element: <SubscriptionPage /> },
      { path: "download", element: <DownloadPage /> },
      { path: "library", element: <LibraryPage /> },
      { path: "settings", element: <SettingsPage /> },
      { path: "anime/:id", element: <AnimePage /> },
      { path: "library/item", element: <LibraryItemPage /> },
      { path: "*", element: <Navigate to="/discovery" replace /> },
    ],
  },
]);
