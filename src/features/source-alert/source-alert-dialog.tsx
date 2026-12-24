import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertDialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import { Globe, Heart, Settings2, Sparkles, Star } from "lucide-react";
import { Illustration } from "@/components/illustration";
import { Button } from "@/components/ui/button";
import { useSettings } from "@/hooks/useSettings";
import { retryBangumiData, useSourceStatus } from "@/hooks/useSourceStatus";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { mirrorEnabled } from "@/types/settings";
import { cn } from "@/lib/utils";
import { sheetOnMobile } from "@/lib/mobile";

/** 设置页里网络设置的位置：高级设置自动展开并滚动到这里 */
export const NETWORK_SETTINGS_PATH = "/settings?focus=network";
/** 这两个页面的内容全部来自 Bangumi：连不上时弹窗一直挂着 */
const WATCHED_PAGES = ["/discovery", "/schedule"];
/** 点「确定」后弹窗先收起，过这么久仍连不上就重新弹出 */
const REOPEN_MS = 450;

/** 这个页面上是否要显示「连不上 Bangumi」弹窗 */
export function useSourceBlocked(pathname: string): boolean {
  const unreachable = useSourceStatus().data?.officialUnreachable === true;
  const settings = useSettings().data;
  const onboarding = useQuery({ queryKey: queryKeys.appInfo, queryFn: ipc.getAppInfo, staleTime: Infinity }).data?.onboarding !== false;
  return unreachable && !!settings && !mirrorEnabled(settings.network) && !onboarding && WATCHED_PAGES.includes(pathname);
}

/**
 * 官方 Bangumi 连不上、又没有备用源时，发现页与时间表上一直显示这个弹窗：
 * 点「确定」会重试一次并暂时收起，仍连不上就立即重新弹出；连通或切换备用源后自动消失。
 * 首次启动引导里有自己的网络检测，引导期间不弹
 */
export function SourceAlertDialog({ pathname, onNavigate }: { pathname: string; onNavigate: (to: string) => void }) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const blocked = useSourceBlocked(pathname);
  const [hidden, setHidden] = useState(false);
  useEffect(() => {
    if (!hidden) return;
    const timer = window.setTimeout(() => setHidden(false), REOPEN_MS);
    return () => window.clearTimeout(timer);
  }, [hidden]);

  const confirm = () => {
    setHidden(true);
    void retryBangumiData(qc);
  };

  return (
    <AlertDialog.Root open={blocked && !hidden} onOpenChange={(v) => !v && confirm()}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/40 backdrop-blur-[2px]" />
        <AlertDialog.Content
          className={cn("fixed top-1/2 left-1/2 z-50 w-[min(400px,92vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in overflow-hidden rounded-[28px] border-2 border-accent/25 bg-surface-2 shadow-pop", sheetOnMobile)}
        >
          {/* 顶部：粉色渐变底 + 浮动的吉祥物 + 闪烁的小装饰 */}
          <div className="relative flex h-44 items-end justify-center overflow-hidden bg-[linear-gradient(180deg,var(--accent-soft),transparent)]">
            <div aria-hidden className="absolute -top-10 -left-8 size-32 rounded-full bg-accent/10" />
            <div aria-hidden className="absolute -top-6 -right-10 size-28 rounded-full bg-accent/10" />
            <Deco icon={Sparkles} className="top-6 left-10 size-5 text-accent" delay="0s" />
            <Deco icon={Star} className="top-14 left-20 size-3.5 fill-current text-amber-400" delay="0.8s" />
            <Deco icon={Heart} className="top-8 right-12 size-4 fill-current text-accent/70" delay="0.4s" />
            <Deco icon={Sparkles} className="top-20 right-20 size-3.5 text-amber-400" delay="1.2s" />
            <Illustration name="error" className="relative -mb-3 size-44 motion-safe:animate-bob" />
          </div>

          <div className="px-7 pt-3 pb-6 text-center">
            <AlertDialog.Title className="text-[18px] font-bold tracking-wide text-fg">{t("sourceAlert.title")}</AlertDialog.Title>
            <AlertDialog.Description className="mt-2 text-[13px] leading-relaxed text-balance text-fg-muted mobile:text-sm">{t("sourceAlert.desc")}</AlertDialog.Description>

            <ul className="mt-4 flex flex-col gap-2 text-left">
              <Tip icon={Globe}>{t("sourceAlert.tipProxy")}</Tip>
              <Tip icon={Settings2}>{t("sourceAlert.tipMirror")}</Tip>
            </ul>

            <div className="mt-5 flex flex-col gap-2">
              <AlertDialog.Action asChild>
                <Button variant="primary" size="lg" className="w-full rounded-full shadow-[0_6px_16px_-6px_var(--accent)]" onClick={() => onNavigate(NETWORK_SETTINGS_PATH)}>
                  <Settings2 />
                  {t("sourceAlert.openSettings")}
                </Button>
              </AlertDialog.Action>
              <AlertDialog.Cancel asChild>
                <Button size="lg" className="w-full rounded-full bg-accent-soft text-accent hover:bg-accent/20">
                  {t("sourceAlert.ok")}
                </Button>
              </AlertDialog.Cancel>
            </div>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

function Deco({ icon: Icon, className, delay }: { icon: typeof Star; className: string; delay: string }) {
  return <Icon aria-hidden strokeWidth={2.25} style={{ animationDelay: delay }} className={cn("absolute motion-safe:animate-twinkle", className)} />;
}

function Tip({ icon: Icon, children }: { icon: typeof Star; children: string }) {
  return (
    <li className="flex items-center gap-2.5 rounded-2xl bg-accent-soft/60 px-3.5 py-2.5 text-[12.5px] leading-snug text-fg">
      <span className="flex size-7 shrink-0 items-center justify-center rounded-full bg-surface-2 text-accent shadow-card">
        <Icon className="size-3.5" strokeWidth={2.25} />
      </span>
      {children}
    </li>
  );
}
