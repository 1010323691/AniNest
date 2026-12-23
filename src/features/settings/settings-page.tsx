import { useMobilePolicy, mobilePolicy } from "@/services/mobile-policy";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Collapsible } from "radix-ui";
import { ChevronDown, FileText, FolderCog, RotateCcw, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Navigate, useParams, useSearchParams } from "react-router";
import { Page } from "@/components/page";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Segmented } from "@/components/ui/segmented";
import { Select } from "@/components/ui/select";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { ErrorState } from "@/components/feedback/error-state";
import { Skeleton } from "@/components/ui/skeleton";
import { useResetSettings, useSettings, useUpdateSettings } from "@/hooks/useSettings";
import { chooseDirectory } from "@/components/directory-picker";
import { ipc } from "@/services/ipc";
import { isAndroid, isDesktopLocal, isDesktopRemote, isRemoteBackend, isDesktopShell, setRuntimeContext, useRuntimeContext } from "@/services/runtime";
import { toast } from "@/stores/toast";
import type { AppError, ClientPrefs, Location } from "@/types/app";
import { ALL_SITES, type Resolution, type Settings, type Site, type SubtitleFallback } from "@/types/settings";
import { Chip } from "@/components/ui/chip";
import { Input } from "@/components/ui/input";
import { CommitInput, DirectoryField, NestedSections, SettingRow, SettingsSection } from "./components";
import { useQuery } from "@tanstack/react-query";
import { LogoMark } from "@/components/logo";
import { queryKeys } from "@/services/queryClient";
import { useUpdateStore } from "@/features/updater/update-store";
import { NotificationChannelsSection, NotificationEventsSection } from "./notification-section";
import { DataSection, SecuritySection } from "./data-section";
import { EnhanceSection } from "./enhance-section";
import { ModeSection } from "./mode-section";
import { WatchModeSection } from "./watch-mode-section";
import { useCloudStatus } from "@/hooks/useCloudStatus";
import { AccountSection } from "./account-section";
import { cn } from "@/lib/utils";
import { useIsMobile } from "@/hooks/useMedia";
import { useUiStore } from "@/stores/ui";
import { MobileTopBar } from "@/components/mobile/top-bar";
import { MOBILE_SECTIONS, MobileSettingsHome, SectionHeader, sectionAvailable, useSectionTitle } from "./mobile-settings";

export function SettingsPage() {
  const { t } = useTranslation();
  const { data, error, refetch, isPending } = useSettings();
  const mobile = useIsMobile();
  const sectionTitle = useSectionTitle();
  const { section: param } = useParams();
  const [params] = useSearchParams();
  const section = MOBILE_SECTIONS.find((k) => k === param && sectionAvailable(k));

  // 二级页只在手机上用：PC 或无效的分组回到设置首页
  if (param && (!mobile || !section)) return <Navigate to="/settings" replace />;
  // 从「无法访问 Bangumi」弹窗过来（?focus=network）：手机直接进网络设置
  if (mobile && !param && params.get("focus") === "network") return <Navigate to="/settings/network" replace />;
  // 从播放页「登录后发弹幕」过来（?focus=account）：手机直接进账号页
  if (mobile && !param && params.get("focus") === "account") return <Navigate to="/settings/account" replace />;

  const mobileHeader = section ? <SectionHeader title={sectionTitle(section)} /> : <MobileTopBar title={t("settings.title")} />;

  return (
    <Page title={t("settings.title")} subtitle={t("settings.subtitle")} mobileHeader={mobile ? mobileHeader : undefined}>
      {isPending ? (
        <SettingsSkeleton />
      ) : error || !data ? (
        <ErrorState title={t("settings.loadFailed")} message={error?.message} onRetry={() => void refetch()} />
      ) : mobile && !section ? (
        <MobileSettingsHome settings={data} />
      ) : (
        <SettingsForm settings={data} section={mobile ? section : undefined} />
      )}
    </Page>
  );
}

type Patch = ReturnType<typeof useUpdateSettings>["patch"];

/** 资源站超过这个数时展开区出现筛选框 */
const FILTER_FROM = 8;

/**
 * 资源站：粘贴链接自动识别格式后添加，程序不内置任何站点地址。
 * 设置页里默认折叠成一行摘要（站点多了不占地方）；还没有站点时直接展开。首次引导里传 `collapsible={false}`
 */
export function SitesSection({ settings: s, patch, collapsible = true }: { settings: Settings; patch: Patch; collapsible?: boolean }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState("");
  const sites = s.subscription.sites;
  const enabled = sites.filter((x) => x.enabled);
  const only = enabled.find((x) => x.id === s.subscription.source);
  const expanded = !collapsible || open || sites.length === 0;
  const keyword = filter.trim().toLowerCase();
  const shown = keyword ? sites.filter((x) => `${x.name} ${x.url}`.toLowerCase().includes(keyword)) : sites;
  const update = (id: string, values: Partial<Site>) => void patch("subscription", { sites: sites.map((x) => (x.id === id ? { ...x, ...values } : x)) });

  const summary = only
    ? t("settings.sites.summaryOnly", { name: only.name, count: sites.length })
    : t("settings.sites.summary", { enabled: enabled.length, count: sites.length });
  const names = enabled.length ? (only ? [only] : enabled).map((x) => x.name).join("、") : t("settings.sites.noneEnabled");

  return (
    <SettingsSection id={collapsible ? "settings-sites" : undefined} title={t("settings.sections.sites")}>
      {collapsible && sites.length > 0 && (
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen((v) => !v)}
          className="group flex min-h-14 w-full cursor-pointer items-center gap-4 px-5 py-3 text-left transition-colors hover:bg-surface-3 mobile:px-4 mobile:active:bg-surface-3"
        >
          <div className="min-w-0 flex-1">
            <div className="text-[14px] mobile:text-[15px]">{summary}</div>
            <div className={cn("mt-0.5 truncate text-xs", enabled.length ? "text-fg-subtle" : "text-warning")}>{names}</div>
          </div>
          <ChevronDown className={cn("size-4 shrink-0 text-fg-subtle transition-transform duration-200", open && "rotate-180")} />
        </button>
      )}
      {expanded && (
        <>
          <AddSiteRow sites={sites} patch={patch} />
          {sites.length > FILTER_FROM && (
            <div className="px-5 py-2.5">
              <Input className="w-full" aria-label={t("settings.sites.filter")} placeholder={t("settings.sites.filter")} value={filter} onChange={(e) => setFilter(e.target.value)} />
            </div>
          )}
          {sites.length === 0 ? (
            <div className="flex min-h-14 items-center px-5 py-3 text-[13px] text-fg-muted">{t("settings.sites.empty")}</div>
          ) : (
            <div className={cn("divide-y divide-border", collapsible && "max-h-[26rem] overflow-y-auto mobile:max-h-none")}>
              {shown.length === 0 && <div className="flex min-h-14 items-center px-5 py-3 text-[13px] text-fg-muted">{t("settings.sites.noMatch")}</div>}
              {shown.map((site) => (
                <div key={site.id} className={cn("flex min-h-14 items-center gap-4 px-5 py-3 mobile:gap-2 mobile:px-4", !site.enabled && "text-fg-subtle")}>
                  <div className="min-w-0 flex-1">
                    <label htmlFor={`site-${site.id}`} className="block truncate text-[14px] mobile:text-[15px]">
                      {site.name}
                    </label>
                    <div className="mt-0.5 truncate text-xs text-fg-subtle" title={site.url}>
                      {site.kind === "bangumiPage" ? t("settings.sites.kindPage") : t("settings.sites.kindSearch")} · {site.url}
                    </div>
                  </div>
                  <Button size="sm" variant="ghost" className="mobile:size-11 mobile:px-0" aria-label={t("settings.sites.remove")} title={t("settings.sites.remove")} onClick={() => void patch("subscription", { sites: sites.filter((x) => x.id !== site.id) })}>
                    <Trash2 />
                  </Button>
                  <Switch id={`site-${site.id}`} title={t("settings.sites.enable")} checked={site.enabled} onCheckedChange={(v) => update(site.id, { enabled: v })} />
                </div>
              ))}
            </div>
          )}
          {enabled.length > 1 && (
            <SettingRow label={t("settings.preference.source")} hint={t("settings.preference.sourceHint")}>
              <Select
                aria-label={t("settings.preference.source")}
                value={only ? only.id : ALL_SITES}
                onChange={(v) => void patch("subscription", { source: v })}
                options={[{ value: ALL_SITES, label: t("sources.all") }, ...enabled.map((site) => ({ value: site.id, label: site.name }))]}
              />
            </SettingRow>
          )}
        </>
      )}
    </SettingsSection>
  );
}

function AddSiteRow({ sites, patch }: { sites: Site[]; patch: Patch }) {
  const { t } = useTranslation();
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const [result, setResult] = useState<string>();

  const add = async () => {
    const link = input.trim();
    if (!link || busy) return;
    setBusy(true);
    setError(undefined);
    setResult(undefined);
    try {
      const found = await ipc.detectSite(link);
      // 同一站点重复添加时以新识别的格式为准（并重新启用）
      const saved = await patch("subscription", { sites: [...sites.filter((x) => x.id !== found.site.id), found.site] });
      if (saved) {
        setInput("");
        setResult(t("settings.sites.added", { name: found.site.name, keyword: found.keyword, count: found.items }));
      }
    } catch (e) {
      setError((e as AppError).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <SettingRow stacked label={t("settings.sites.add")} hint={result ?? t("settings.sites.addHint")} error={error} htmlFor="add-site">
      <div className="flex w-full items-center gap-2 mobile:flex-col mobile:items-stretch">
        <Input
          id="add-site"
          className="min-w-0 flex-1 font-mono"
          placeholder="https://"
          value={input}
          invalid={!!error}
          disabled={busy}
          onChange={(e) => {
            setInput(e.target.value);
            setError(undefined);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") void add();
          }}
        />
        {/* 固定宽度：「识别中…」与「识别并添加」切换时不挤动输入框 */}
        <Button size="sm" className="w-28 mobile:h-11 mobile:w-full" disabled={busy || !input.trim()} onClick={() => void add()}>
          {busy ? t("settings.sites.detecting") : t("settings.sites.detect")}
        </Button>
      </div>
    </SettingRow>
  );
}

/** 按点选顺序排列的降级档位：点一下加到末尾，再点一下移除 */
function FallbackOrder<T extends string>({ label, options, value, onChange }: { label: string; options: { value: T; label: string }[]; value: T[]; onChange: (next: T[]) => void }) {
  return (
    <div role="group" aria-label={label} className="flex flex-wrap gap-2 mobile:[&>button]:h-10">
      {options.map((o) => {
        const i = value.indexOf(o.value);
        return (
          <Chip key={o.value} active={i >= 0} onClick={() => onChange(i >= 0 ? value.filter((v) => v !== o.value) : [...value, o.value])}>
            {i >= 0 ? `${i + 1} · ${o.label}` : o.label}
          </Chip>
        );
      })}
    </div>
  );
}

const RESOLUTION_LABEL: Record<Exclude<Resolution, "any">, string> = { "2160p": "4K", "1080p": "1080P", "720p": "720P" };

function FallbackRows({ s, patch }: { s: Settings; patch: Patch }) {
  const { t } = useTranslation();
  const sub = s.subscription;
  const resOptions = (["1080p", "720p", "2160p"] as const).filter((r) => r !== sub.preferredResolution).map((r) => ({ value: r, label: RESOLUTION_LABEL[r] }));
  const subLabel: Record<SubtitleFallback, string> = {
    "zh-Hans": t("settings.preference.subtitleHans"),
    "zh-Hant": t("settings.preference.subtitleHant"),
    unknown: t("settings.advanced.fallbackUnknown"),
  };
  const subChoices: SubtitleFallback[] = sub.subtitleLanguage === "zh-Hans" ? ["zh-Hant", "unknown"] : sub.subtitleLanguage === "zh-Hant" ? ["zh-Hans", "unknown"] : ["unknown"];
  // 旧开关「允许未标注字幕」并入降级顺序：开着时视同末尾有「未标注」
  const subValue = sub.allowUnknownSubtitle && !sub.subtitleFallback.includes("unknown") ? [...sub.subtitleFallback, "unknown" as const] : sub.subtitleFallback;
  return (
    <>
      {sub.preferredResolution !== "any" && (
        <SettingRow stacked label={t("settings.advanced.resolutionFallback")} hint={t("settings.advanced.fallbackHint")}>
          <FallbackOrder
            label={t("settings.advanced.resolutionFallback")}
            options={resOptions}
            value={sub.resolutionFallback.filter((r) => r !== sub.preferredResolution)}
            onChange={(v) => void patch("subscription", { resolutionFallback: v })}
          />
        </SettingRow>
      )}
      <SettingRow stacked label={t("settings.advanced.subtitleFallback")} hint={t("settings.advanced.fallbackHint")}>
        <FallbackOrder
          label={t("settings.advanced.subtitleFallback")}
          options={subChoices.map((v) => ({ value: v, label: subLabel[v] }))}
          value={subValue.filter((v) => subChoices.includes(v))}
          onChange={(v) => void patch("subscription", { subtitleFallback: v, allowUnknownSubtitle: false })}
        />
      </SettingRow>
    </>
  );
}

function SettingsSkeleton() {
  return (
    <div className="flex max-w-3xl flex-col gap-8">
      {[3, 2, 2].map((rows, i) => (
        <div key={i}>
          <Skeleton className="mb-3 h-4 w-24" />
          <div className="flex flex-col gap-px overflow-hidden rounded-xl">
            {Array.from({ length: rows }, (_, j) => (
              <Skeleton key={j} className="h-14 rounded-none" />
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}

/** 手机设置首页的条目，也是二级页 /settings/:section 的取值 */
export type MobileSection = "account" | "watchMode" | "general" | "security" | "storage" | "sites" | "preference" | "selection" | "download" | "player" | "enhance" | "network" | "notification" | "data";

function SettingsForm({ settings: s, section }: { settings: Settings; section?: MobileSection }) {
  const { t } = useTranslation();
  const { patch, error } = useUpdateSettings();
  const [localErrors, setLocalErrors] = useState<Record<string, string>>({});
  const fieldError = (field: string) => localErrors[field] ?? (error?.code === "validation" && error.field === field ? error.message : undefined);
  // 目录冲突（两个目录相同或互相包含）由后端归到下载目录；显示在用户刚改的那一行，
  // 否则在常用设置里改媒体库目录时，错误落在折叠的高级设置下看不到
  const [pickedDir, setPickedDir] = useState<"downloadDir" | "libraryDir">();
  const dirError = (key: "downloadDir" | "libraryDir") => {
    if (error?.code !== "validation" || !error.field?.startsWith("storage.")) return undefined;
    return pickedDir ? (pickedDir === key ? error.message : undefined) : fieldError(`storage.${key}`);
  };

  /** 整数输入：非法时保留输入并在原处提示，不提交。 */
  const commitInt = (field: string, raw: string, min: number, max: number, save: (n: number) => void) => {
    const n = Number(raw);
    if (raw === "" || !Number.isInteger(n) || n < min || n > max) {
      setLocalErrors((e) => ({ ...e, [field]: t("settings.rangeError", { min, max }) }));
      return;
    }
    setLocalErrors(({ [field]: _, ...rest }) => rest);
    save(n);
  };

  const commitNumber = (field: string, raw: string, min: number, max: number, save: (n: number) => void) => {
    const n = Number(raw);
    if (raw === "" || !Number.isFinite(n) || n < min || n > max) {
      setLocalErrors((e) => ({ ...e, [field]: t("settings.rangeError", { min, max }) }));
      return;
    }
    setLocalErrors(({ [field]: _, ...rest }) => rest);
    save(n);
  };

  // 0 表示随机端口，其余需在 1024–65535
  const commitPort = (raw: string) =>
    commitInt("download.listenPort", raw, 0, 65535, (n) => {
      if (n !== 0 && n < 1024) {
        setLocalErrors((e) => ({ ...e, "download.listenPort": t("settings.rangeError", { min: 1024, max: 65535 }) }));
        return;
      }
      void patch("download", { listenPort: n });
    });

  const pickDir = async (key: "downloadDir" | "libraryDir", title: string) => {
    try {
      const dir = await chooseDirectory(title, s.storage[key]);
      if (dir) {
        setPickedDir(key);
        await patch("storage", { [key]: dir });
      }
    } catch (e) {
      toast.error(t("common.errorTitle"), (e as AppError).message);
    }
  };

  const ctx = useRuntimeContext();
  const desktopLocal = isDesktopLocal();
  const desktopRemote = isDesktopRemote();
  const remoteBackend = isRemoteBackend();

  const updateClientPref = async (prefs: Partial<ClientPrefs>) => {
    try {
      const nextPrefs = await ipc.saveClientPrefs(prefs);
      setRuntimeContext({ ...ctx, prefs: nextPrefs });
    } catch (e) {
      toast.error(t("common.errorTitle"), (e as AppError).message);
    }
  };

  // 手机端主题按设备保存在本机（默认浅色），不写服务端，PC 照旧
  const mobile = useIsMobile();
  const { mobileTheme, setMobileTheme } = useUiStore();
  const themeValue = mobile ? mobileTheme : desktopRemote ? (ctx.prefs?.theme ?? s.general.theme) : s.general.theme;
  const langValue = desktopRemote ? (ctx.prefs?.language ?? s.general.language) : s.general.language;
  const autostartValue = desktopRemote ? (ctx.prefs?.launchAtLogin ?? false) : s.general.launchAtLogin;
  const trayValue = desktopRemote ? (ctx.prefs?.minimizeToTray ?? true) : s.general.minimizeToTray;

  const cloud = useCloudStatus().data?.available ?? false;
  const toc = [
    ...(cloud ? [{ id: "settings-account", label: t("settings.account.title") }] : []),
    { id: "settings-watch-mode", label: t("watchMode.title") },
    ...(isDesktopShell ? [{ id: "settings-mode", label: t("mode.tocTitle") }] : []),
    { id: "settings-storage", label: t("settings.sections.storage") },
    { id: "settings-sites", label: t("settings.sections.sites") },
    { id: "settings-preference", label: t("settings.sections.preference") },
    { id: "settings-general", label: t("settings.sections.general") },
    ...(remoteBackend ? [{ id: "settings-security", label: t("settings.security.title") }] : []),
    { id: "settings-advanced", label: t("settings.advanced.title") },
    { id: "settings-about", label: t("settings.about.title") },
  ];

  const adv = useAdvancedBlocks({ s, patch, fieldError, dirError, commitInt, commitNumber, commitPort, pickDir, error });
  const blocks = {
    account: <AccountSection />,
    watchMode: <WatchModeSection settings={s} />,
    storage: (
      <>
      <SettingsSection id="settings-storage" title={t("settings.sections.storage")}>
        <SettingRow stacked label={t("settings.storage.libraryDir")} hint={t("settings.storage.libraryDirHint")} error={dirError("libraryDir")} htmlFor="library-dir">
          <DirectoryField
            id="library-dir"
            value={s.storage.libraryDir}
            onPick={() => void pickDir("libraryDir", t("settings.storage.pickTitleLibrary"))}
            onOpen={desktopLocal ? () => void ipc.openLocation("library").catch((e: AppError) => toast.error(t("common.errorTitle"), e.message)) : undefined}
          />
        </SettingRow>
      </SettingsSection>
      </>
    ),
    sites: <SitesSection settings={s} patch={patch} />,
    preference: (
      <>
      <SettingsSection id="settings-preference" title={t("settings.sections.preference")}>
        <SettingRow label={t("settings.preference.selectionMode")} hint={t("settings.preference.selectionModeHint")}>
          <Segmented
            aria-label={t("settings.preference.selectionMode")}
            value={s.subscription.selectionMode}
            onChange={(v) => void patch("subscription", { selectionMode: v })}
            options={[
              { value: "auto", label: t("settings.preference.selectionAuto") },
              { value: "pinnedGroup", label: t("settings.preference.selectionPinned") },
            ]}
          />
        </SettingRow>
        <SettingRow label={t("settings.preference.resolution")}>
          <Segmented
            aria-label={t("settings.preference.resolution")}
            value={s.subscription.preferredResolution}
            onChange={(v) => void patch("subscription", { preferredResolution: v })}
            options={[
              { value: "2160p", label: "4K" },
              { value: "1080p", label: "1080P" },
              { value: "720p", label: "720P" },
              { value: "any", label: t("settings.preference.resolutionAny") },
            ]}
          />
        </SettingRow>
        <SettingRow label={t("settings.preference.subtitle")}>
          <Segmented
            aria-label={t("settings.preference.subtitle")}
            value={s.subscription.subtitleLanguage}
            onChange={(v) => void patch("subscription", { subtitleLanguage: v })}
            options={[
              { value: "zh-Hans", label: t("settings.preference.subtitleHans") },
              { value: "zh-Hant", label: t("settings.preference.subtitleHant") },
              { value: "any", label: t("settings.preference.subtitleAny") },
            ]}
          />
        </SettingRow>
      </SettingsSection>
      </>
    ),
    general: (
      <>
      <SettingsSection id="settings-general" title={t("settings.sections.general")}>
        <SettingRow label={t("settings.appearance.theme")}>
          <Segmented
            aria-label={t("settings.appearance.theme")}
            value={themeValue}
            onChange={(v) => (mobile ? setMobileTheme(v) : void (desktopRemote ? updateClientPref({ theme: v }) : patch("general", { theme: v })))}
            options={[
              { value: "system", label: t("settings.appearance.themeSystem") },
              { value: "light", label: t("settings.appearance.themeLight") },
              { value: "dark", label: t("settings.appearance.themeDark") },
            ]}
          />
        </SettingRow>
        <SettingRow label={t("settings.appearance.language")}>
          <Select
            aria-label={t("settings.appearance.language")}
            value={langValue}
            onChange={(v) => void (desktopRemote ? updateClientPref({ language: v }) : patch("general", { language: v }))}
            options={[
              { value: "zh-CN", label: "简体中文" },
              { value: "en-US", label: "English" },
            ]}
          />
        </SettingRow>
        {/* 开机启动与托盘只对桌面版有意义；服务端版随 Docker 容器启动 */}
        {isDesktopShell && (
          <>
            <SettingRow label={t("settings.startup.launchAtLogin")} hint={t("settings.startup.launchAtLoginHint")} htmlFor="launch-at-login">
              <Switch
                id="launch-at-login"
                checked={autostartValue}
                onCheckedChange={(v) => void (desktopRemote ? updateClientPref({ launchAtLogin: v }) : patch("general", { launchAtLogin: v }))}
              />
            </SettingRow>
            <SettingRow label={t("settings.startup.minimizeToTray")} hint={t("settings.startup.minimizeToTrayHint")} htmlFor="minimize-to-tray">
              <Switch
                id="minimize-to-tray"
                checked={trayValue}
                onCheckedChange={(v) => void (desktopRemote ? updateClientPref({ minimizeToTray: v }) : patch("general", { minimizeToTray: v }))}
              />
            </SettingRow>
          </>
        )}
      </SettingsSection>
      </>
    ),
    security: remoteBackend ? <SecuritySection /> : null,
  };

  // 手机二级页：只显示这一组设置，分组标题用小号灰字
  if (section) {
    const content: Record<MobileSection, ReactNode> = { ...blocks, ...adv, data: (<>{adv.data}{adv.reset}</>) };
    return (
      <div className="flex flex-col gap-6">
        <NestedSections.Provider value={true}>{content[section]}</NestedSections.Provider>
      </div>
    );
  }

  return (
    <div className="flex items-start gap-10">
      <Toc items={toc} />
      <div className="flex max-w-3xl min-w-0 flex-1 flex-col gap-8 mobile:gap-6">
      {blocks.account}

      {blocks.watchMode}

      {isDesktopShell && <ModeSection />}

      {blocks.storage}

      {blocks.sites}

      {blocks.preference}

      {blocks.general}

      {remoteBackend && (
        <div id="settings-security" className="scroll-mt-6">
          {blocks.security}
        </div>
      )}

      <AdvancedSettings blocks={adv} error={error} />

      <AboutSection />
      </div>
    </div>
  );
}

/** 左侧目录：点击滚到对应分区，滚动时高亮当前所在的分区 */
function Toc({ items }: { items: { id: string; label: string }[] }) {
  const { t } = useTranslation();
  const [current, setCurrent] = useState(items[0]?.id);
  const ids = items.map((i) => i.id).join(",");
  const nav = useRef<HTMLElement>(null);
  useEffect(() => {
    // 页面的滚动容器是 Page 里那层 overflow-y-auto：取标题已经越过容器上沿的最后一个分区；滚到底时取最后一个
    const scroller = nav.current?.closest(".overflow-y-auto");
    if (!scroller) return;
    const update = () => {
      const top = scroller.getBoundingClientRect().top + 120;
      const list = ids.split(",");
      if (scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 4) return setCurrent(list[list.length - 1]);
      let cur = list[0];
      for (const id of list) {
        const el = document.getElementById(id);
        if (el && el.getBoundingClientRect().top <= top) cur = id;
      }
      setCurrent(cur);
    };
    update();
    scroller.addEventListener("scroll", update, { passive: true });
    return () => scroller.removeEventListener("scroll", update);
  }, [ids]);
  return (
    <nav ref={nav} aria-label={t("settings.title")} className="sticky top-0 hidden w-44 shrink-0 flex-col gap-0.5 lg:flex">
      {items.map((i) => (
        <button
          key={i.id}
          type="button"
          aria-current={current === i.id ? "true" : undefined}
          onClick={() => {
            document.getElementById(i.id)?.scrollIntoView({ behavior: "smooth", block: "start" });
          }}
          className={cn(
            // 名称放不下时换行，这一项随之增高，不挤到上下两项
            "min-h-9 cursor-pointer rounded-lg px-3 py-2 text-left text-[14px] leading-5 text-fg-muted transition-colors hover:bg-surface-3 hover:text-fg",
            current === i.id && "bg-surface-2 font-semibold text-fg shadow-card hover:bg-surface-2",
          )}
        >
          {i.label}
        </button>
      ))}
    </nav>
  );
}

/** 关于：版本号与手动检查更新（与侧栏底部的入口共用同一套检查逻辑） */
function AboutSection() {
  const { t } = useTranslation();
  const { info, phase, check, skipped } = useUpdateStore();
  const appInfo = useQuery({ queryKey: queryKeys.appInfo, queryFn: ipc.getAppInfo, staleTime: Infinity });
  const version = info?.currentVersion ?? appInfo.data?.version;
  const available = !!info && info.version !== skipped;
  const onCheck = () => {
    if (available) return useUpdateStore.setState({ open: true });
    void check(true)
      .then((found) => !found && toast.success(t("updater.upToDate"), version ? `v${version}` : undefined))
      .catch((e: AppError) => toast.error(t("updater.checkFailed"), e.message));
  };
  return (
    <SettingsSection id="settings-about" title={t("settings.about.title")}>
      <div className="flex min-h-16 items-center gap-4 px-5 py-3 mobile:flex-wrap mobile:gap-3 mobile:px-4">
        <LogoMark className="size-10 shrink-0" />
        <div className="min-w-0 flex-1">
          <div className="text-[14px] font-medium">AniNest{version ? ` v${version}` : ""}</div>
          <div className="mt-0.5 text-xs text-fg-subtle">{available ? t("settings.about.available", { version: info.version }) : t("settings.about.credit")}</div>
        </div>
        <Button size="sm" className="mobile:h-10" variant={available ? "primary" : "outline"} disabled={phase === "checking"} onClick={onCheck}>
          {available ? t("updater.install") : t("updater.check")}
        </Button>
      </div>
    </SettingsSection>
  );
}

interface AdvancedProps {
  s: Settings;
  patch: Patch;
  fieldError: (field: string) => string | undefined;
  dirError: (key: "downloadDir" | "libraryDir") => string | undefined;
  commitInt: (field: string, raw: string, min: number, max: number, save: (n: number) => void) => void;
  commitNumber: (field: string, raw: string, min: number, max: number, save: (n: number) => void) => void;
  commitPort: (raw: string) => void;
  pickDir: (key: "downloadDir" | "libraryDir", title: string) => Promise<void>;
  error: AppError | null | undefined;
}

/** 高级设置里的字段：后端校验报错落在这些字段上时自动展开，免得错误藏在折叠里 */
const ADVANCED_FIELDS = /^(download\.|network\.|notification\.|diagnostics\.|storage\.(downloadDir|organizeMode)|subscription\.(excludeWords|refreshIntervalMinutes|waitMinutes|switch|speedSelection|autoUpgrade|resolutionFallback|subtitleFallback))/;

/** 高级设置的各分组：PC 收在折叠区里依次显示，手机上各自是一个二级页 */
function useAdvancedBlocks({ s, patch, fieldError, dirError, commitInt, commitNumber, commitPort, pickDir }: AdvancedProps) {
  const { t } = useTranslation();
  const reset = useResetSettings();
  const openLocation = (loc: Location) => ipc.openLocation(loc).catch((e: AppError) => toast.error(t("common.errorTitle"), e.message));
  return {
    selection: (
      <>
        <SettingsSection id="settings-adv-selection" title={t("settings.advanced.selection")}>
          <SettingRow label={t("settings.preference.excludeWords")} hint={t("settings.preference.excludeWordsHint")} error={fieldError("subscription.excludeWords")} htmlFor="global-exclude">
            <CommitInput
              id="global-exclude"
              className="w-56"
              invalid={!!fieldError("subscription.excludeWords")}
              value={s.subscription.excludeWords}
              onCommit={(v) => void patch("subscription", { excludeWords: v.trim() })}
            />
          </SettingRow>
          <SettingRow label={t("settings.advanced.wait")} hint={t("settings.advanced.waitHint")} error={fieldError("subscription.waitMinutes")} htmlFor="wait">
            <CommitInput id="wait" type="number" min={0} max={1440} className="w-28 text-right" invalid={!!fieldError("subscription.waitMinutes")} value={s.subscription.waitMinutes} onCommit={(r) => commitInt("subscription.waitMinutes", r, 0, 1440, (n) => void patch("subscription", { waitMinutes: n }))} />
          </SettingRow>
          <FallbackRows s={s} patch={patch} />
          <SettingRow label={t("settings.advanced.speedSelection")} hint={t("settings.advanced.speedSelectionHint")} htmlFor="speed-selection">
            <Switch id="speed-selection" checked={s.subscription.speedSelection} onCheckedChange={(v) => void patch("subscription", { speedSelection: v })} />
          </SettingRow>
          <SettingRow label={t("settings.advanced.autoUpgrade")} hint={t("settings.advanced.autoUpgradeHint")} htmlFor="auto-upgrade">
            <Switch id="auto-upgrade" checked={s.subscription.autoUpgrade} onCheckedChange={(v) => void patch("subscription", { autoUpgrade: v })} />
          </SettingRow>
          <SettingRow label={t("settings.advanced.switchWindow")} hint={t("settings.advanced.switchWindowHint")} error={fieldError("subscription.switchWindowMinutes")} htmlFor="switch-window">
            <CommitInput id="switch-window" type="number" min={1} max={1440} className="w-28 text-right" invalid={!!fieldError("subscription.switchWindowMinutes")} value={s.subscription.switchWindowMinutes} onCommit={(r) => commitInt("subscription.switchWindowMinutes", r, 1, 1440, (n) => void patch("subscription", { switchWindowMinutes: n }))} />
          </SettingRow>
          <SettingRow label={t("settings.advanced.switchProgress")} hint={t("settings.advanced.switchProgressHint")} error={fieldError("subscription.switchMinProgress")} htmlFor="switch-progress">
            <CommitInput id="switch-progress" type="number" min={1} max={100} className="w-28 text-right" invalid={!!fieldError("subscription.switchMinProgress")} value={s.subscription.switchMinProgress} onCommit={(r) => commitInt("subscription.switchMinProgress", r, 1, 100, (n) => void patch("subscription", { switchMinProgress: n }))} />
          </SettingRow>
          <SettingRow label={t("settings.advanced.refresh")} hint={t("settings.advanced.refreshHint")} error={fieldError("subscription.refreshIntervalMinutes")} htmlFor="refresh">
            <CommitInput id="refresh" type="number" min={10} max={1440} className="w-28 text-right" invalid={!!fieldError("subscription.refreshIntervalMinutes")} value={s.subscription.refreshIntervalMinutes} onCommit={(r) => commitInt("subscription.refreshIntervalMinutes", r, 10, 1440, (n) => void patch("subscription", { refreshIntervalMinutes: n }))} />
          </SettingRow>
        </SettingsSection>
      </>
    ),
    download: (
      <>
        <SettingsSection id="settings-adv-download" title={t("settings.advanced.download")}>
          <SettingRow stacked label={t("settings.storage.downloadDir")} hint={t("settings.storage.downloadDirHint")} error={dirError("downloadDir")} htmlFor="download-dir">
            <DirectoryField id="download-dir" value={s.storage.downloadDir} onPick={() => void pickDir("downloadDir", t("settings.storage.pickTitleDownload"))} />
          </SettingRow>
          <SettingRow label={t("settings.advanced.organizeMode")} hint={t("settings.advanced.organizeHint")}>
            <Select
              aria-label={t("settings.advanced.organizeMode")}
              value={s.storage.organizeMode}
              onChange={(v) => void patch("storage", { organizeMode: v })}
              options={[
                { value: "hardlinkFirst", label: t("settings.advanced.organizeHardlink") },
                { value: "copy", label: t("settings.advanced.organizeCopy") },
              ]}
            />
          </SettingRow>
          <SettingRow label={t("settings.advanced.maxDownload")} hint={t("settings.advanced.speedHint")} error={fieldError("download.maxDownloadKib")} htmlFor="max-dl">
            <CommitInput id="max-dl" type="number" min={0} className="w-28 text-right" invalid={!!fieldError("download.maxDownloadKib")} value={s.download.maxDownloadKib} onCommit={(r) => commitInt("download.maxDownloadKib", r, 0, 10_000_000, (n) => void patch("download", { maxDownloadKib: n }))} />
          </SettingRow>
          <SettingRow label={t("settings.advanced.maxUpload")} hint={t("settings.advanced.speedHint")} error={fieldError("download.maxUploadKib")} htmlFor="max-ul">
            <CommitInput id="max-ul" type="number" min={0} className="w-28 text-right" invalid={!!fieldError("download.maxUploadKib")} value={s.download.maxUploadKib} onCommit={(r) => commitInt("download.maxUploadKib", r, 0, 10_000_000, (n) => void patch("download", { maxUploadKib: n }))} />
          </SettingRow>
          <SettingRow label={t("settings.advanced.maxActive")} error={fieldError("download.maxActiveDownloads")} htmlFor="max-active">
            <CommitInput id="max-active" type="number" min={1} max={20} className="w-28 text-right" invalid={!!fieldError("download.maxActiveDownloads")} value={s.download.maxActiveDownloads} onCommit={(r) => commitInt("download.maxActiveDownloads", r, 1, 20, (n) => void patch("download", { maxActiveDownloads: n }))} />
          </SettingRow>
          <SettingRow label={t("settings.advanced.seed")} htmlFor="seed">
            <Switch id="seed" checked={s.download.seedAfterComplete} onCheckedChange={(v) => void patch("download", { seedAfterComplete: v })} />
          </SettingRow>
          {s.download.seedAfterComplete && (
            <>
              <SettingRow label={t("settings.advanced.seedRatio")} hint={t("settings.advanced.seedRatioHint")} error={fieldError("download.seedRatioLimit")} htmlFor="seed-ratio">
                <CommitInput
                  id="seed-ratio"
                  type="number"
                  min={0}
                  max={100}
                  step={0.1}
                  className="w-28 text-right"
                  invalid={!!fieldError("download.seedRatioLimit")}
                  value={s.download.seedRatioLimit}
                  onCommit={(r) => commitNumber("download.seedRatioLimit", r, 0, 100, (n) => void patch("download", { seedRatioLimit: n }))}
                />
              </SettingRow>
              <SettingRow label={t("settings.advanced.seedTime")} hint={t("settings.advanced.seedTimeHint")} error={fieldError("download.seedTimeLimitMinutes")} htmlFor="seed-time">
                <CommitInput id="seed-time" type="number" min={0} className="w-28 text-right" invalid={!!fieldError("download.seedTimeLimitMinutes")} value={s.download.seedTimeLimitMinutes} onCommit={(r) => commitInt("download.seedTimeLimitMinutes", r, 0, 525_600, (n) => void patch("download", { seedTimeLimitMinutes: n }))} />
              </SettingRow>
              <SettingRow label={t("settings.advanced.deleteAfterSeeding")} hint={t("settings.advanced.deleteAfterSeedingHint")} htmlFor="delete-after-seeding">
                <Switch id="delete-after-seeding" checked={s.download.deleteAfterSeeding} onCheckedChange={(v) => void patch("download", { deleteAfterSeeding: v })} />
              </SettingRow>
            </>
          )}
          <SettingRow label={t("settings.advanced.skipUnneeded")} hint={t("settings.advanced.skipUnneededHint")} htmlFor="skip-unneeded">
            <Switch id="skip-unneeded" checked={s.download.skipUnneededFiles} onCheckedChange={(v) => void patch("download", { skipUnneededFiles: v })} />
          </SettingRow>
          {/* 监听端口只对桌面本地模式有效；Docker 服务端由 BT_PORT 环境变量决定 */}
          {isDesktopLocal() && (
            <SettingRow label={t("settings.advanced.listenPort")} hint={t("settings.advanced.listenPortHint")} error={fieldError("download.listenPort")} htmlFor="listen-port">
              <CommitInput id="listen-port" type="number" min={0} max={65535} className="w-28 text-right" invalid={!!fieldError("download.listenPort")} value={s.download.listenPort} onCommit={(r) => commitPort(r)} />
            </SettingRow>
          )}
        </SettingsSection>
      </>
    ),
    player: (
      <>
        <SettingsSection id="settings-adv-player" title={t("settings.sections.player")}>
          <SettingRow label={t("settings.player.autoPlayNext")} htmlFor="auto-play-next">
            <Switch id="auto-play-next" checked={s.player.autoPlayNext} onCheckedChange={(v) => void patch("player", { autoPlayNext: v })} />
          </SettingRow>
          <SettingRow label={t("settings.player.resumePlayback")} htmlFor="resume">
            <Switch id="resume" checked={s.player.resumePlayback} onCheckedChange={(v) => void patch("player", { resumePlayback: v })} />
          </SettingRow>
          <SettingRow label={t("settings.player.autoSkip")} hint={t("settings.player.autoSkipHint")} htmlFor="auto-skip">
            <Switch id="auto-skip" checked={s.player.autoSkip} onCheckedChange={(v) => void patch("player", { autoSkip: v })} />
          </SettingRow>
          {isAndroid && <MobileTransferSettings />}
          {s.general.autoProbe != null && (
            <>
              <SettingRow label={t("probe.auto")} hint={t("probe.autoHint")} htmlFor="auto-probe">
                <Switch id="auto-probe" checked={s.general.autoProbe} onCheckedChange={(autoProbe) => void patch("general", { autoProbe })} />
              </SettingRow>
              {s.general.prefetchNext != null && (
                <SettingRow label={t("probe.prefetchNext")} hint={t("probe.prefetchHint")} htmlFor="prefetch-next">
                  <Switch id="prefetch-next" checked={s.general.prefetchNext} onCheckedChange={(prefetchNext) => void patch("general", { prefetchNext })} />
                </SettingRow>
              )}
              <SettingRow label={t("probe.concurrency")}>
                <Select
                  aria-label={t("probe.concurrency")}
                  value={String(s.general.probeConcurrency ?? 0)}
                  options={[0, 2, 5, 10].map(n => ({ value: String(n), label: n ? String(n) : t("probe.unlimited") }))}
                  onChange={value => void patch("general", { probeConcurrency: Number(value) })}
                />
              </SettingRow>
            </>
          )}
          {/* 硬件解码只作用于桌面本地模式的 mpv */}
          {isDesktopLocal() && (
            <SettingRow label={t("settings.player.hardwareDecoding")} hint={t("settings.player.hardwareDecodingHint")} htmlFor="hwdec">
              <Switch id="hwdec" checked={s.player.hardwareDecoding} onCheckedChange={(v) => void patch("player", { hardwareDecoding: v })} />
            </SettingRow>
          )}
          {/* 截图（播放器里按 s）存到系统「图片」目录下的 AniNest */}
          {isDesktopLocal() && (
            <SettingRow label={t("settings.player.screenshots")} hint={t("settings.player.screenshotsHint")}>
              <Button size="sm" variant="outline" onClick={() => void openLocation("screenshots")}>
                <FolderCog />
                {t("settings.player.openScreenshots")}
              </Button>
            </SettingRow>
          )}
        </SettingsSection>
      </>
    ),
    // 超分与插帧作用于桌面本地模式的 mpv
    enhance: isDesktopLocal() ? <EnhanceSection s={s} patch={patch} /> : null,
    network: (
      <>
        <SettingsSection id="settings-network" title={t("settings.advanced.network")}>
          <SettingRow stacked label={t("settings.advanced.proxy")} hint={t("settings.advanced.proxyHint")} error={fieldError("network.proxyUrl")} htmlFor="proxy">
            <CommitInput id="proxy" className="w-full font-mono" placeholder="http://127.0.0.1:7890" invalid={!!fieldError("network.proxyUrl")} value={s.network.proxyUrl} onCommit={(r) => void patch("network", { proxyUrl: r })} />
          </SettingRow>
          <SettingRow label={t("settings.advanced.mirror")} hint={t("settings.advanced.mirrorHint")}>
            <Select
              aria-label={t("settings.advanced.mirror")}
              value={s.network.bangumiMirror}
              onChange={(v) => void patch("network", { bangumiMirror: v })}
              options={[
                { value: "off", label: t("settings.advanced.mirrorOff") },
                { value: "bgmLat", label: t("settings.advanced.mirrorBgmLat") },
                { value: "anibt", label: t("settings.advanced.mirrorAnibt") },
                { value: "custom", label: t("settings.advanced.mirrorCustom") },
              ]}
            />
          </SettingRow>
          {s.network.bangumiMirror === "custom" && (
            <>
              <SettingRow stacked label={t("settings.advanced.mirrorApi")} hint={t("settings.advanced.mirrorApiHint")} error={fieldError("network.bangumiApiUrl")} htmlFor="mirror-api">
                <CommitInput id="mirror-api" className="w-full font-mono" placeholder="https://api.example.com" invalid={!!fieldError("network.bangumiApiUrl")} value={s.network.bangumiApiUrl} onCommit={(r) => void patch("network", { bangumiApiUrl: r })} />
              </SettingRow>
              <SettingRow stacked label={t("settings.advanced.mirrorImage")} hint={t("settings.advanced.mirrorImageHint")} error={fieldError("network.bangumiImageUrl")} htmlFor="mirror-image">
                <CommitInput id="mirror-image" className="w-full font-mono" placeholder="https://img.example.com" invalid={!!fieldError("network.bangumiImageUrl")} value={s.network.bangumiImageUrl} onCommit={(r) => void patch("network", { bangumiImageUrl: r })} />
              </SettingRow>
            </>
          )}
          <SettingRow label={t("settings.advanced.bangumiWeb")} hint={t("settings.advanced.bangumiWebHint")} htmlFor="bangumi-web">
            <Switch id="bangumi-web" checked={s.network.bangumiWeb} onCheckedChange={(v) => void patch("network", { bangumiWeb: v })} />
          </SettingRow>
        </SettingsSection>
      </>
    ),
    notification: (
      <>
        <NotificationChannelsSection s={s} patch={patch} fieldError={fieldError} />
        <NotificationEventsSection s={s} patch={patch} />
      </>
    ),
    data: (
      <>
        <DataSection>
          <SettingRow label={t("settings.advanced.logLevel")} hint={t("settings.advanced.logLevelHint")}>
            <Select
              aria-label={t("settings.advanced.logLevel")}
              value={s.diagnostics.logLevel}
              onChange={(v) => void patch("diagnostics", { logLevel: v })}
              options={(["error", "warn", "info", "debug", "trace"] as const).map((v) => ({ value: v, label: v.toUpperCase() }))}
            />
          </SettingRow>
          {isDesktopShell && <div className="flex flex-wrap gap-2 px-5 py-3">
            <Button size="sm" variant="outline" onClick={() => void openLocation("logs")}>
              <FileText />
              {t("settings.advanced.openLogs")}
            </Button>
            {isDesktopLocal() && (
              <Button size="sm" variant="outline" onClick={() => void openLocation("data")}>
                <FolderCog />
                {t("settings.advanced.openData")}
              </Button>
            )}
          </div>}
        </DataSection>
      </>
    ),
    reset: (
      <>
        <div className="flex justify-end px-1 mobile:[&>button]:w-full">
          <ConfirmDialog
            danger
            title={t("settings.advanced.resetConfirmTitle")}
            description={t("settings.advanced.resetConfirmDesc")}
            confirmLabel={t("settings.advanced.reset")}
            onConfirm={() => reset.mutate()}
            trigger={
              <Button size="sm" variant="ghost" className="mobile:h-11 mobile:w-full mobile:bg-surface-2 mobile:text-danger" disabled={reset.isPending}>
                <RotateCcw />
                {t("settings.advanced.reset")}
              </Button>
            }
          />
        </div>
      </>
    ),
  };
}

type AdvancedBlocks = ReturnType<typeof useAdvancedBlocks>;

/** 非必要配置统一收纳于此，默认折叠，每次进入设置页都收起 */
function AdvancedSettings({ blocks, error }: { blocks: AdvancedBlocks; error: AppError | null | undefined }) {
  const { t } = useTranslation();
  // 从「无法访问 Bangumi」弹窗过来（?focus=network）：展开并滚动到网络设置
  const [params] = useSearchParams();
  const focus = params.get("focus");
  const [open, setOpen] = useState(focus === "network");
  const failedField = error?.code === "validation" ? error.field : undefined;
  useEffect(() => {
    if (failedField && ADVANCED_FIELDS.test(failedField)) setOpen(true);
  }, [failedField]);
  useEffect(() => {
    if (focus !== "network") return;
    setOpen(true);
    const frame = requestAnimationFrame(() => document.getElementById("settings-network")?.scrollIntoView({ behavior: "smooth", block: "start" }));
    return () => cancelAnimationFrame(frame);
  }, [focus]);

  return (
    <Collapsible.Root id="settings-advanced" className="scroll-mt-6" open={open} onOpenChange={setOpen}>
      <h2 className="mb-3 text-base font-bold">{t("settings.advanced.title")}</h2>
      <Collapsible.Trigger className="group flex w-full items-center justify-between rounded-xl bg-surface-2 px-5 py-4 text-left shadow-card transition-colors hover:bg-surface-3 data-[state=open]:rounded-b-none mobile:min-h-14 mobile:px-4">
        <div>
          <div className="text-[14px] font-medium">{t("settings.advanced.expand")}</div>
          <div className="mt-0.5 text-xs text-fg-subtle">{t("settings.advanced.hint")}</div>
        </div>
        <ChevronDown className="size-4 text-fg-subtle transition-transform duration-200 group-data-[state=open]:rotate-180" />
      </Collapsible.Trigger>

      <Collapsible.Content className="flex flex-col gap-8 rounded-b-xl border-t border-border bg-surface-2/50 px-4 pt-6 pb-5 shadow-card mobile:gap-6 mobile:px-2 mobile:pt-3">
        <NestedSections.Provider value={true}>
          {blocks.selection}
          {blocks.download}
          {blocks.player}
          {blocks.enhance}
          {blocks.network}
          {blocks.notification}
          {blocks.data}
          {blocks.reset}
        </NestedSections.Provider>
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

function MobileTransferSettings() {
  const { t } = useTranslation();
  const state = useMobilePolicy();
  const [quota, setQuota] = useState(4);
  const cache = (size?: number, clear = false) => invoke<number>("api", { cmd: "android_cache", args: { size, clear } })
    .then(value => { setQuota(value); if (clear) toast.success(t("android.cleared")); })
    .catch((error: AppError) => toast.error(t("common.errorTitle"), error.message));
  useEffect(() => { void cache(); }, []);
  return <>
    <SettingRow label={t("android.data")} hint={t("android.dataHint")} htmlFor="mobile-data">
      <Switch id="mobile-data" checked={state.data} onCheckedChange={value => void mobilePolicy("data", value)} />
    </SettingRow>
    {state.data && <SettingRow label={t("android.probe")} htmlFor="mobile-probe">
      <Switch id="mobile-probe" checked={state.probe} onCheckedChange={value => void mobilePolicy("probe", value)} />
    </SettingRow>}
    <SettingRow label={t("android.cache")}>
      <Select aria-label={t("android.cache")} value={String(quota)} options={[2,4,8,16,32].map(n => ({ value: String(n), label: n+" GiB" }))} onChange={v => void cache(Number(v))} />
    </SettingRow>
    <SettingRow label={t("android.clean")}>
      <Button size="sm" variant="outline" onClick={() => void cache(undefined, true)}>{t("android.clean")}</Button>
    </SettingRow>
  </>;
}
