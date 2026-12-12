import { invoke } from "@tauri-apps/api/core";
import { isAndroid } from "@/services/runtime";
import type { ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link, useLocation, useNavigate } from "react-router";
import { Bell, ChevronLeft, ChevronRight, Database, Download, HardDrive, Heart, KeyRound, MonitorPlay, Palette, Play, Rss, SlidersHorizontal, Sparkles, Wifi, type LucideIcon } from "lucide-react";
import { LogoMark } from "@/components/logo";
import { Button } from "@/components/ui/button";
import { useUpdateStore } from "@/features/updater/update-store";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { isDesktopLocal, isRemoteBackend } from "@/services/runtime";
import { useUiStore } from "@/stores/ui";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { Settings } from "@/types/settings";
import type { MobileSection } from "./settings-page";

interface Entry {
  key: MobileSection;
  icon: LucideIcon;
  color: string;
  label: string;
  value?: string;
  sub?: string;
}

/** 每个二级页的标题，与首页条目名称一致 */
export function useSectionTitle() {
  const { t } = useTranslation();
  return (key: MobileSection): string =>
    ({
      watchMode: t("watchMode.title"),
      general: t("settings.mobile.appearance"),
      security: t("settings.security.title"),
      storage: t("settings.sections.storage"),
      sites: t("settings.sections.sites"),
      preference: t("settings.sections.preference"),
      selection: t("settings.advanced.selection"),
      download: t("settings.advanced.download"),
      player: t("settings.sections.player"),
      enhance: t("settings.enhance.title"),
      network: t("settings.advanced.network"),
      notification: t("settings.sections.notification"),
      data: t("settings.data.title"),
    })[key];
}

export const MOBILE_SECTIONS: MobileSection[] = ["watchMode", "general", "security", "storage", "sites", "preference", "selection", "download", "player", "enhance", "network", "notification", "data"];

/** 当前环境下有内容的二级页（访问密码只在网页服务端，画质增强只在桌面本地） */
export function sectionAvailable(key: MobileSection): boolean {
  if (isAndroid) return ["general", "sites", "preference", "player", "network"].includes(key);
  if (key === "security") return isRemoteBackend();
  if (key === "enhance") return isDesktopLocal();
  return true;
}

/** 手机设置首页：应用卡片 + 分组列表，点条目进二级页 */
export function MobileSettingsHome({ settings: s }: { settings: Settings }) {
  const { t } = useTranslation();
  const title = useSectionTitle();
  const mobileTheme = useUiStore((st) => st.mobileTheme);
  const themeLabel = { system: t("settings.appearance.themeSystem"), light: t("settings.appearance.themeLight"), dark: t("settings.appearance.themeDark") }[mobileTheme];
  const langLabel = s.general.language === "en-US" ? "English" : "简体中文";
  const res = s.subscription.preferredResolution;
  const sites = s.subscription.sites;
  const enabled = sites.filter((x) => x.enabled).length;

  const entry = (key: MobileSection, icon: LucideIcon, color: string, extra: Partial<Entry> = {}): Entry => ({ key, icon, color, label: title(key), ...extra });
  const groups: { title: string; items: Entry[] }[] = [
    {
      title: t("settings.sections.general"),
      items: [
        entry("watchMode", MonitorPlay, "#2f9bd9", { value: s.general.watchMode === "online" ? t("watchMode.online") : t("watchMode.library") }),
        entry("general", Palette, "#6b6fd6", { value: `${themeLabel} · ${langLabel}` }),
        entry("security", KeyRound, "#61666d"),
      ],
    },
    {
      title: t("settings.mobile.groupSubscribe"),
      items: [
        entry("storage", HardDrive, "#d98b2b", { sub: s.storage.libraryDir }),
        entry("sites", Rss, "#f08a24", { value: t("settings.sites.summary", { enabled, count: sites.length }) }),
        entry("preference", Heart, "#e5406a", { value: res === "any" ? t("settings.preference.resolutionAny") : res === "2160p" ? "4K" : res.toUpperCase() }),
        entry("selection", SlidersHorizontal, "#8b5cf6", { sub: t("settings.mobile.selectionHint") }),
        entry("download", Download, "#12a46b", { sub: t("settings.mobile.downloadHint") }),
      ],
    },
    { title: t("settings.sections.player"), items: [entry("player", Play, "#e5406a"), entry("enhance", Sparkles, "#7f76b8")] },
    {
      title: t("settings.mobile.groupOther"),
      items: [entry("network", Wifi, "#2f9bd9", { sub: t("settings.mobile.networkHint") }), entry("notification", Bell, "#f0a020"), entry("data", Database, "#61666d")],
    },
  ];

  return (
    <div className="flex flex-col gap-2">
      <AppCard />
      {groups.map((g) => {
        const items = g.items.filter((i) => sectionAvailable(i.key));
        if (!items.length) return null;
        return (
          <section key={g.title}>
            <h2 className="px-3 pt-2 pb-1.5 text-[13px] text-fg-muted">{g.title}</h2>
            <div className="divide-y divide-border overflow-hidden rounded-xl bg-surface-2 shadow-card">
              {items.map((i) => (
                <Cell key={i.key} entry={i} />
              ))}
            </div>
          </section>
        );
      })}
    </div>
  );
}

function Cell({ entry: e }: { entry: Entry }) {
  const Icon = e.icon;
  return (
    <Link to={`/settings/${e.key}`} className="flex min-h-[52px] items-center gap-3 px-3 py-2 active:bg-surface-3">
      <span className="flex size-7 shrink-0 items-center justify-center rounded-lg text-white" style={{ background: e.color }}>
        <Icon className="size-4" />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block text-[15px]">{e.label}</span>
        {e.sub && <span className="mt-0.5 block truncate text-xs text-fg-muted">{e.sub}</span>}
      </span>
      {e.value && <span className="max-w-[45%] shrink-0 truncate text-sm text-fg-muted">{e.value}</span>}
      <ChevronRight className="size-4 shrink-0 text-fg-subtle" />
    </Link>
  );
}

/** 顶部应用卡片：版本号与检查更新（与 PC「关于」共用更新逻辑） */
function AppCard() {
  const { t } = useTranslation();
  const { info, phase, check, skipped } = useUpdateStore();
  const appInfo = useQuery({ queryKey: queryKeys.appInfo, queryFn: ipc.getAppInfo, staleTime: Infinity });
  const version = info?.currentVersion ?? appInfo.data?.version;
  const available = !!info && info.version !== skipped;
  const androidUpdate = useQuery({
    queryKey: ["android-release"], enabled: false, retry: false,
    queryFn: () => invoke<string | null>("api", {cmd: "android_update", args: {}}),
  });
  const onCheck = () => {
    if (isAndroid) {
      if (androidUpdate.data) {
        void invoke("api", {cmd: "open_android_release", args: {tag: androidUpdate.data}})
          .catch((e: AppError) => toast.error(t("updater.checkFailed"), e.message));
      } else {
        void androidUpdate.refetch().then(r => {
          if (r.error) toast.error(t("updater.checkFailed"), r.error.message);
          else if (!r.data) toast.success(t("updater.upToDate"), version ? "v" + version : undefined);
        });
      }
      return;
    }
    if (available) return useUpdateStore.setState({ open: true });
    void check(true)
      .then((found) => !found && toast.success(t("updater.upToDate"), version ? `v${version}` : undefined))
      .catch((e: AppError) => toast.error(t("updater.checkFailed"), e.message));
  };
  return (
    <div className="flex items-center gap-3 rounded-xl bg-surface-2 p-3 shadow-card">
      <LogoMark className="size-12 shrink-0 rounded-xl" />
      <div className="min-w-0 flex-1">
        <div className="text-base font-semibold">AniNest{version ? ` v${version}` : ""}</div>
        <div className="mt-0.5 truncate text-xs text-fg-muted">{available ? t("settings.about.available", { version: info.version }) : t("settings.about.credit")}</div>
      </div>
      {isAndroid && <Button size="sm" className="h-10 rounded-full" variant="outline" disabled={androidUpdate.isFetching} onClick={onCheck}>
        {androidUpdate.data ? "↓ " + androidUpdate.data : t("updater.check")}
      </Button>}
      {!isAndroid && <Button size="sm" className="h-10 shrink-0 rounded-full px-3.5" variant={available ? "primary" : "outline"} disabled={phase === "checking"} onClick={onCheck}>
        {available ? t("updater.install") : t("updater.check")}
      </Button>}
    </div>
  );
}

/** 二级页吸顶头部：返回 + 标题 */
export function SectionHeader({ title, action }: { title: string; action?: ReactNode }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const location = useLocation();
  return (
    <div className="flex h-12 items-center gap-1 pr-2 pl-1">
      <button
        type="button"
        aria-label={t("common.back")}
        // 从首页点进来的直接后退；直接打开二级页时回到设置首页
        onClick={() => (location.key !== "default" ? navigate(-1) : navigate("/settings", { replace: true }))}
        className="flex size-11 items-center justify-center rounded-full active:bg-surface-3"
      >
        <ChevronLeft className="size-6" />
      </button>
      <h1 className="min-w-0 flex-1 truncate text-[17px] font-semibold">{title}</h1>
      {action}
    </div>
  );
}
