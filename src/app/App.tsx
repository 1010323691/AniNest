import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider } from "react-router";
import { TooltipProvider } from "@/components/ui/tooltip";
import { Toaster } from "@/components/feedback/toaster";
import { DirectoryPickerHost } from "@/components/directory-picker";
import { WebPlayer } from "@/features/library/web-player";
import { WhatsNewDialog } from "@/features/whats-new/whats-new-dialog";
import { UpdateDialog } from "@/features/updater/update-dialog";
import { isTauri, isWeb } from "@/services/runtime";
import { useApplyPreferences } from "@/hooks/useApplyPreferences";
import { useServerUpgradeReload } from "@/hooks/useServerUpgradeReload";
import { useSettings } from "@/hooks/useSettings";
import { useSubscriptionEvents } from "@/hooks/useSubscriptions";
import { queryClient } from "@/services/queryClient";
import { router } from "./router";

function Preferences() {
  const { data } = useSettings();
  useApplyPreferences(data);
  useSubscriptionEvents();
  useServerUpgradeReload();
  return null;
}

export function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <TooltipProvider delayDuration={300}>
        <Preferences />
        <RouterProvider router={router} />
        <WhatsNewDialog />
        {isTauri && <UpdateDialog />}
        <Toaster />
        {isWeb && <DirectoryPickerHost />}
        {isWeb && <WebPlayer />}
      </TooltipProvider>
    </QueryClientProvider>
  );
}
