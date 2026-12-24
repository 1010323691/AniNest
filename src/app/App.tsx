import { isAndroid } from "@/services/runtime";
import { useSettingsEvents } from "@/hooks/useWatchMode";
import { useCallback, useState, useSyncExternalStore } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider } from "react-router";
import { TooltipProvider } from "@/components/ui/tooltip";
import { Toaster } from "@/components/feedback/toaster";
import { DirectoryPickerHost } from "@/components/directory-picker";
import { FollowDowngradePrompts } from "@/components/anime/downgrade-dialog";
import { WebPlayer } from "@/features/library/web-player";
import { SourcePicker } from "@/features/online/source-picker";
import { WhatsNewDialog } from "@/features/whats-new/whats-new-dialog";
import { LoginGuideDialog } from "@/features/login-guide/login-guide-dialog";
import { UpdateDialog } from "@/features/updater/update-dialog";
import { AuthGate } from "@/features/auth/auth-gate";
import { ModeSetupPage } from "@/features/mode/mode-setup-page";
import { RemoteGate } from "@/features/mode/remote-gate";
import { HeldDownloadsDialog } from "@/features/download/held-downloads";
import { OnboardingDialog } from "@/features/onboarding/onboarding-dialog";
import { SourceAlertDialog } from "@/features/source-alert/source-alert-dialog";
import { isDesktopRemote, isRemoteBackend, isWeb, useRuntimeContext } from "@/services/runtime";
import { useCloudSyncEvents } from "@/hooks/useCloudSync";
import { useApplyPreferences } from "@/hooks/useApplyPreferences";
import { useServerUpgradeReload } from "@/hooks/useServerUpgradeReload";
import { useSettings } from "@/hooks/useSettings";
import { useIsMobile } from "@/hooks/useMedia";
import { useUiStore } from "@/stores/ui";
import { useSourceWatcher } from "@/hooks/useSourceStatus";
import { useSubscriptionEvents } from "@/hooks/useSubscriptions";
import { queryClient } from "@/services/queryClient";
import { router } from "./router";

function Preferences() {
  const ctx = useRuntimeContext();
  const { data } = useSettings();
  // 远程客户端模式下主题与语言取自客户端共享偏好，不受服务端其他设备覆盖
  // 手机端主题按设备保存在本机（默认浅色），不跟服务端设置走，PC 不受影响
  const mobile = useIsMobile();
  const mobileTheme = useUiStore((s) => s.mobileTheme);
  const effectiveTheme = mobile ? mobileTheme : isDesktopRemote() ? ctx.prefs?.theme : data?.general.theme;
  const effectiveLang = isDesktopRemote() ? ctx.prefs?.language : data?.general.language;
  useApplyPreferences(effectiveTheme, effectiveLang);
  useSubscriptionEvents();
  useSettingsEvents();
  useServerUpgradeReload();
  useSourceWatcher();
  useCloudSyncEvents();
  return null;
}

/** 弹窗等挂在路由之外的组件读取当前页面路径 */
const usePathname = () => useSyncExternalStore(router.subscribe, () => router.state.location.pathname);

function Main() {
  const pathname = usePathname();
  const [newsSettled, setNewsSettled] = useState(false);
  const onNewsSettled = useCallback(() => setNewsSettled(true), []);
  return (
    <>
      <Preferences />
      <RouterProvider router={router} />
      <OnboardingDialog />
      <SourceAlertDialog pathname={pathname} onNavigate={(to) => void router.navigate(to)} />
      {!isAndroid && <HeldDownloadsDialog onNavigate={(to) => void router.navigate(to)} />}
      <WhatsNewDialog onSettled={onNewsSettled} />
      {newsSettled && <LoginGuideDialog pathname={pathname} onNavigate={(to) => void router.navigate(to)} />}
      <UpdateDialog />
      {!isAndroid && <FollowDowngradePrompts pathname={pathname} />}
      {isRemoteBackend() && <DirectoryPickerHost />}
      <WebPlayer onNavigate={(to) => void router.navigate(to)} />
      <SourcePicker />
    </>
  );
}

export function App() {
  const ctx = useRuntimeContext();
  useApplyPreferences(ctx.mode === "pending" ? ctx.prefs?.theme : undefined, ctx.mode === "pending" ? ctx.prefs?.language : undefined);

  return (
    <QueryClientProvider client={queryClient}>
      <TooltipProvider delayDuration={300}>
        {ctx.mode === "pending" ? (
          <ModeSetupPage />
        ) : ctx.mode === "remote" ? (
          <RemoteGate>
            <Main />
          </RemoteGate>
        ) : isWeb ? (
          <AuthGate>
            <Main />
          </AuthGate>
        ) : (
          <Main />
        )}
        <Toaster />
      </TooltipProvider>
    </QueryClientProvider>
  );
}
