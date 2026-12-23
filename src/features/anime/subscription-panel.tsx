import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertDialog, Collapsible } from "radix-ui";
import { AlertCircle, ChevronDown, Info, PackageSearch, SearchX } from "lucide-react";
import { useTranslation } from "react-i18next";
import { RANGE_REQUIRED_OVER } from "@/components/anime/follow-action";
import { Button } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { Segmented } from "@/components/ui/segmented";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Tooltip } from "@/components/ui/tooltip";
import { InfoTip } from "@/components/ui/info-tip";
import { useIsMobile, useIsTouch } from "@/hooks/useMedia";
import { sheetOnMobile } from "@/lib/mobile";
import { CommitInput, NestedSections, SettingRow, SettingsSection } from "@/features/settings/components";
import { useSettings } from "@/hooks/useSettings";
import { useUpdateSubscription } from "@/hooks/useSubscriptions";
import { useIsOnlineMode } from "@/hooks/useWatchMode";
import { useHeldDialog } from "@/features/download/held-downloads";
import { formatEpisodes, pinLabel, subtitleLabel } from "@/components/anime/group-version-list";
import { SwitchGroupDialog } from "@/components/anime/pick-group-dialog";
import { formatBytes, formatRelative, formatSpeed } from "@/lib/format";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { AppError } from "@/types/app";
import type { GroupSummary, Release, Subscription, SubscriptionPatch } from "@/types/anime";
import { cn } from "@/lib/utils";
import { toast } from "@/stores/toast";

export function SubscriptionPanel({
  subscription: sub,
  settingsOpen,
  onSettingsOpenChange,
  withSettings = true,
  bare,
}: {
  subscription: Subscription;
  settingsOpen?: boolean;
  onSettingsOpenChange?: (open: boolean) => void;
  /** 手机端把资源列表与订阅设置拆进两个抽屉：资源抽屉里不带设置 */
  withSettings?: boolean;
  /** 放进抽屉时去掉卡片外观 */
  bare?: boolean;
}) {
  const { t, i18n } = useTranslation();
  const releases = useQuery<Release[], AppError>({ queryKey: queryKeys.releases(sub.id), queryFn: () => ipc.listReleases(sub.id) });
  const touch = useIsTouch();
  const statusText = sub.lastError ?? sub.lastNotice;
  const rows = releases.data ?? [];
  const testing = rows.filter(r => r.probeState === "testing").length;
  const waiting = rows.filter(r => r.probeState === "pending").length;
  const online = useIsOnlineMode();
  const missing = sub.missingEpisodes.filter(ep => !rows.some(r => r.episode === ep && r.probeState));
  const timedOut = [...new Set(rows.filter(r => r.probeState === "timeout" && r.episode != null
    && !rows.some(other => other.episode === r.episode && (other.status === "selected" || (other.probeState && other.probeState !== "timeout"))))
    .map(r => r.episode!))].sort((a, b) => a - b);
  const badge = (
    <span
      role={sub.lastError ? "alert" : "status"}
      tabIndex={touch ? undefined : 0}
      className={cn(
        "flex min-w-0 cursor-help items-center gap-1.5 rounded-md px-2 py-0.5 text-xs touch:min-h-8",
        sub.lastError ? "bg-danger-soft text-danger" : "bg-surface-3 text-warning",
      )}
    >
      {sub.lastError ? <AlertCircle className="size-3.5 shrink-0" /> : <Info className="size-3.5 shrink-0" />}
      <span className="truncate">{sub.lastError ? t("subscription.hasError") : t("subscription.hasNotice")}</span>
    </span>
  );

  return (
    <section className={cn("flex flex-col gap-5", bare ? "gap-4" : "rounded-xl bg-surface-2 p-5 shadow-card mobile:gap-4 mobile:p-4")}>
      {/* 错误状态与「上次检查」共用同一行，出错时原位替换，详情悬停查看，不插入横幅推挤下方内容 */}
      <div className="flex h-6 items-center justify-between gap-4 mobile:h-auto mobile:min-h-8">
        <h2 className="flex items-baseline gap-2.5 text-[17px] font-bold">
          {/* 抽屉里标题已在抽屉顶部，只留数量 */}
          {!bare && t("subscription.releases")}
          {releases.data && <span className="text-[13px] font-normal text-fg-muted">{t("anime.releaseCount", { count: releases.data.length })}</span>}
        </h2>
        {statusText ? (
          // 触屏没有悬停：点徽标查看详情
          touch ? (
            <InfoTip label={t("subscription.statusDetail")} side="bottom" content={<span className="block break-all">{statusText}</span>}>
              {badge}
            </InfoTip>
          ) : (
            <Tooltip side="left" content={<span className="block max-w-80 break-all">{statusText}</span>}>
              {badge}
            </Tooltip>
          )
        ) : (
          <span className="text-xs text-fg-subtle">{t("subscription.lastChecked", { time: formatRelative(sub.lastCheckedAt, i18n.language) })}</span>
        )}
      </div>

      {(testing + waiting > 0 || timedOut.length > 0) && (
        <div role="status" className="-mt-2 space-y-1 text-xs leading-relaxed text-fg-muted mobile:text-[13px]">
          {testing + waiting > 0 && <p>{t("subscription.comparing", { testing, waiting })}</p>}
          {timedOut.length > 0 && <p>{t("subscription.noTransfer", { episodes: formatEpisodes(timedOut) })}</p>}
        </div>
      )}
      {sub.downloadHold && sub.status === "active" && !online && (
        <div role="status" className="-mt-2 flex items-center gap-3 rounded-lg bg-surface-3 px-3 py-2 text-xs text-fg-muted mobile:mt-0 mobile:text-[13px]">
          <span className="min-w-0 flex-1">{t("heldDownloads.panel")}</span>
          <button type="button" onClick={() => useHeldDialog.getState().show()} className="shrink-0 font-medium text-accent hover:underline touch:min-h-10">
            {t("heldDownloads.view")}
          </button>
        </div>
      )}
      {missing.length > 0 && (
        <div role="status" className="-mt-2 flex items-start gap-2 rounded-lg bg-surface-3 px-3 py-2 text-xs text-warning mobile:mt-0 mobile:text-[13px]">
          <SearchX className="mt-px size-3.5 shrink-0" />
          <span>{t("subscription.missingDesc", { episodes: formatEpisodes(missing) })}</span>
        </div>
      )}
      {/* 列表区最少保留三行的高度：加载骨架换成结果（哪怕只有一行）时，下方的订阅设置不移动 */}
      <div className="min-h-[185px] mobile:min-h-0">
        <ReleaseList subscriptionId={sub.id} checked={sub.lastCheckedAt != null || sub.status !== "active"} releases={releases.data} loading={releases.isPending} error={releases.isError && !releases.data ? releases.error : null} onRetry={() => void releases.refetch()} />
      </div>
      {withSettings && <SubscriptionSettings sub={sub} open={settingsOpen} onOpenChange={onSettingsOpenChange} />}
    </section>
  );
}

function ReleaseList({
  subscriptionId,
  checked,
  releases,
  loading,
  error,
  onRetry,
}: {
  subscriptionId: number;
  /** 是否已查找过资源（暂停、归档的订阅不会查找，视同已查）：刚追的番首次查找还没结束时显示「正在查找」，而不是「没有找到」 */
  checked: boolean;
  releases: Release[] | undefined;
  loading: boolean;
  error: AppError | null;
  onRetry: () => void;
}) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const [showAll, setShowAll] = useState(false);
  const choose = useMutation<void, AppError, { releaseId: number; episode?: number }>({
    mutationFn: ({ releaseId, episode }) => ipc.chooseRelease(releaseId, episode),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: queryKeys.releases(subscriptionId) });
      void qc.invalidateQueries({ queryKey: queryKeys.subscriptions });
      void qc.invalidateQueries({ queryKey: queryKeys.downloads });
      toast.success(t("subscription.chosen"), t("subscription.chosenDesc"));
    },
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });
  if (loading) {
    return (
      <div aria-hidden className="divide-y divide-border overflow-hidden rounded-xl border border-border bg-surface-2">
        {Array.from({ length: 3 }, (_, i) => (
          <div key={i} className="flex h-[61px] animate-pulse items-center gap-4 px-5">
            <div className="h-4 w-10 rounded bg-surface-3" />
            <div className="h-3.5 flex-1 rounded bg-surface-3" />
          </div>
        ))}
      </div>
    );
  }
  if (error) {
    // 读取失败与「暂无资源」分开显示，原位给出重试
    return (
      <div role="alert" className="flex items-center gap-3 rounded-xl border border-dashed border-border-strong px-5 py-6 text-[13px] text-danger">
        <AlertCircle className="size-5 shrink-0" />
        <span className="min-w-0 flex-1 truncate" title={error.message}>
          {t("subscription.loadFailed")}
        </span>
        <button className="shrink-0 rounded-md px-2 py-0.5 text-xs text-fg-muted hover:bg-surface-3 hover:text-fg" onClick={onRetry}>
          {t("common.retry")}
        </button>
      </div>
    );
  }
  if (!releases?.length) {
    return (
      <div className="flex items-center gap-3 rounded-xl border border-dashed border-border-strong px-5 py-6 text-[13px] text-fg-muted">
        <PackageSearch className={cn("size-5 text-fg-subtle", !checked && "animate-pulse")} />
        {checked ? t("subscription.noReleases") : t("subscription.searching")}
      </div>
    );
  }
  // 默认只看选中的资源，避免信息过载
  const selected = releases.filter((r) => r.status === "selected" || r.episodePending);
  const list = showAll || selected.length === 0 ? releases : selected;

  return (
    <div className="overflow-hidden rounded-xl border border-border bg-surface-2 shadow-card">
      <ul className="max-h-[420px] divide-y divide-border overflow-y-auto">
        {list.map((r) => (
          <ReleaseRow key={r.id} release={r} pending={choose.isPending} onChoose={(episode) => choose.mutate({ releaseId: r.id, episode })} />
        ))}
      </ul>
      {selected.length > 0 && releases.length > selected.length && (
        <button className="w-full border-t border-border py-2.5 text-[13px] text-fg-muted transition-colors hover:bg-surface-3 hover:text-fg" onClick={() => setShowAll((v) => !v)}>
          {showAll ? t("subscription.showSelected") : t("subscription.showAll", { count: releases.length })}
        </button>
      )}
    </div>
  );
}

function ReleaseRow({ release: r, pending, onChoose }: { release: Release; pending: boolean; onChoose: (episode?: number) => void }) {
  const { t, i18n } = useTranslation();
  const touch = useIsTouch();
  const { data: settings } = useSettings();
  const siteNames = new Map(settings?.subscription.sites.map((s) => [s.id, s.name]));
  // choose_release 只接受资源库模式。旧版服务端没有 watchMode 字段。
  const canChoose = !!settings && settings.general.watchMode !== "online";
  const isSelected = !r.episodePending && r.status === "selected";
  const tags = [
    r.episodePending ? t("subscription.episodePending") : null,
    !r.episodePending && r.isBatch && r.episode != null ? t("subscription.batch", { from: r.episode, to: r.epTo ?? "?" }) : null,
    r.probeState === "measured" ? t("probe.average") : r.probeState ? t(`probe.${r.probeState}`) : null,
    r.probeRate ? formatSpeed(r.probeRate) : null,
    r.groupName,
    // 旧版内置来源的短 ID（不含点）已无对应站点，不显示；已移除站点的 host 仍原样显示
    r.site ? (siteNames.get(r.site) ?? (/[.:]|^localhost$/.test(r.site) ? r.site : null)) : null,
    r.resolution,
    subtitleLabel(t, r.subtitle, r.subFormat),
    r.source === "bdrip" ? "BD" : null,
    r.codec === "hevc" ? "HEVC" : null,
    r.version > 1 ? `v${r.version}` : null,
    formatBytes(r.size),
    formatRelative(r.publishedAt, i18n.language),
    r.trusted ? null : t("subscription.untrusted"),
  ].filter(Boolean);
  const episode = r.episodePending || r.episode == null ? "—" : String(r.episode).padStart(2, "0");

  return (
    <li className="group flex items-center gap-4 px-5 py-3 mobile:gap-3 mobile:px-3">
      <span className={cn("w-10 shrink-0 text-center text-[13px] font-semibold tabular-nums mobile:w-8 mobile:text-sm", isSelected ? "text-accent" : "text-fg-subtle")}>
        {r.isBatch ? `${episode}+` : episode}
      </span>
      <div className="min-w-0 flex-1">
        <p data-selectable className="truncate text-[13px] mobile:line-clamp-2 mobile:text-sm mobile:break-all mobile:whitespace-normal" title={r.title}>
          {r.title}
        </p>
        <p className="mt-0.5 truncate text-xs text-fg-subtle mobile:line-clamp-2 mobile:whitespace-normal mobile:text-fg-muted" title={isSelected && r.selectReason ? r.selectReason : undefined}>
          {tags.join(" · ")}
        </p>
      </div>
      {/* 右侧固定宽度槽位：已选显示标记（悬停看理由），其他行悬停时出现「改用此版本」，切换时行宽不变 */}
      <div className="flex w-28 shrink-0 justify-end mobile:w-auto">
        {canChoose && r.episodePending && r.episode != null ? (
          <EpisodeConfirmation release={r} pending={pending} onChoose={onChoose} />
        ) : isSelected ? (
          touch ? (
            <InfoTip label={t("subscription.reasonLabel")} side="left" className="-my-2 py-2" content={r.selectReason ?? t("subscription.selected")}>
              <span
              tabIndex={touch ? undefined : 0}
              className={cn(
                "cursor-help rounded-md px-2 py-0.5 text-xs touch:py-1.5",
                r.downloadState === "downloaded"
                  ? "bg-success/10 text-success"
                  : r.downloadState === "failed"
                    ? "bg-danger-soft text-danger"
                    : "bg-accent-soft text-accent",
              )}
            >
              {r.downloadState
                ? t(`subscription.downloadState.${r.downloadState}`)
                : r.locked
                  ? t("subscription.manual")
                  : t("subscription.selected")}
            </span>
            </InfoTip>
          ) : (
          <Tooltip side="left" content={r.selectReason ?? t("subscription.selected")}>
            <span
              tabIndex={touch ? undefined : 0}
              className={cn(
                "cursor-help rounded-md px-2 py-0.5 text-xs touch:py-1.5",
                r.downloadState === "downloaded"
                  ? "bg-success/10 text-success"
                  : r.downloadState === "failed"
                    ? "bg-danger-soft text-danger"
                    : "bg-accent-soft text-accent",
              )}
            >
              {r.downloadState
                ? t(`subscription.downloadState.${r.downloadState}`)
                : r.locked
                  ? t("subscription.manual")
                  : t("subscription.selected")}
            </span>
          </Tooltip>
          )
        ) : canChoose && !r.episodePending && r.episode != null ? (
          <ConfirmDialog
            title={t("subscription.useThisTitle")}
            description={t("subscription.useThisDesc")}
            confirmLabel={t("subscription.useThis")}
            onConfirm={() => onChoose()}
            trigger={
              <button
                disabled={pending}
                className="rounded-md px-2 py-0.5 text-xs text-fg-muted opacity-0 transition-opacity group-hover:opacity-100 hover:bg-surface-3 hover:text-fg focus-visible:opacity-100 disabled:opacity-50 touch:min-h-9 touch:bg-surface-3 touch:px-3 touch:text-[13px] touch:text-fg touch:opacity-100"
              >
                {t("subscription.useThis")}
              </button>
            }
          />
        ) : null}
      </div>
    </li>
  );
}

function EpisodeConfirmation({ release, pending, onChoose }: { release: Release; pending: boolean; onChoose: (episode: number) => void }) {
  const { t } = useTranslation();
  const options = [
    { from: release.episode, to: release.epTo },
    { from: release.alternateEpisode, to: release.alternateEpTo },
  ];
  return (
    <AlertDialog.Root>
      <AlertDialog.Trigger asChild>
        <button disabled={pending} className="whitespace-nowrap rounded-md px-2 py-0.5 text-xs text-accent hover:bg-accent-soft disabled:opacity-50 touch:min-h-9 touch:bg-accent-soft touch:px-3 touch:text-[13px]">
          {t("subscription.confirmEpisode")}
        </button>
      </AlertDialog.Trigger>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="fixed inset-0 z-50 bg-black/50" />
        <AlertDialog.Content className={cn("fixed top-1/2 left-1/2 z-50 w-[min(460px,90vw)] -translate-x-1/2 -translate-y-1/2 rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop", sheetOnMobile)}>
          <AlertDialog.Title className="text-base font-semibold">{t("subscription.confirmEpisode")}</AlertDialog.Title>
          <AlertDialog.Description className="mt-2 text-[13px] text-fg-muted">{t("subscription.confirmEpisodeDesc")}</AlertDialog.Description>
          <p className="mt-2 break-words text-[13px] mobile:break-all mobile:text-sm">{release.title}</p>
          <div className="mt-6 flex flex-wrap justify-end gap-2 mobile:flex-col-reverse mobile:[&>*]:h-12 mobile:[&>*]:w-full mobile:[&>*]:text-base">
            <AlertDialog.Cancel asChild><Button variant="ghost">{t("common.cancel")}</Button></AlertDialog.Cancel>
            {options.map(({ from, to }) => from != null && (
              <AlertDialog.Action key={from} asChild>
                <Button variant="outline" onClick={() => onChoose(from)}>
                  {to == null ? t("subscription.episodeChoice", { episode: from }) : t("subscription.batch", { from, to })}
                </Button>
              </AlertDialog.Action>
            ))}
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

export function needsDownloadRange(sub: Subscription) {
  const total = sub.anime.eps ?? 0;
  return sub.rangeConfirmed === false && (total <= 0 || total > RANGE_REQUIRED_OVER);
}

/** 单部番剧的订阅细节，属于非必要配置，默认折叠。 */
function SubscriptionSettings({ sub, open, onOpenChange }: { sub: Subscription; open?: boolean; onOpenChange?: (open: boolean) => void }) {
  const { t } = useTranslation();
  return (
    <Collapsible.Root id="subscription-settings" className="scroll-mt-6" open={open} onOpenChange={onOpenChange}>
      <Collapsible.Trigger className="group flex w-full items-center justify-between rounded-xl border border-border bg-surface-2 px-5 py-4 text-left shadow-card transition-colors hover:bg-surface-3 data-[state=open]:rounded-b-none mobile:px-4 mobile:active:bg-surface-3">
        <div>
          <div className="text-[14px] font-medium">{t("subscription.settings")}</div>
          <div className="mt-0.5 text-xs text-fg-subtle mobile:text-fg-muted">{t(needsDownloadRange(sub) ? "subscription.rangePending" : "subscription.settingsHint")}</div>
        </div>
        <ChevronDown className="size-4 text-fg-subtle transition-transform duration-200 group-data-[state=open]:rotate-180" />
      </Collapsible.Trigger>
      <Collapsible.Content className="rounded-b-xl border border-t-0 border-border bg-surface/50 px-4 pt-5 pb-5 mobile:px-2.5 mobile:pt-4">
        <SubscriptionSettingsFields sub={sub} />
      </Collapsible.Content>
    </Collapsible.Root>
  );
}

/** 订阅设置的各项（匹配、来源）：PC 放在折叠卡里，手机放在「订阅设置」抽屉里 */
export function SubscriptionSettingsFields({ sub }: { sub: Subscription }) {
  const { t } = useTranslation();
  const update = useUpdateSubscription();
  const settings = useSettings();
  const pinnedMode = settings.data?.subscription.selectionMode === "pinnedGroup";
  const [switching, setSwitching] = useState(false);
  const pinned = pinLabel(t, sub);
  // 手机：标签在上、控件在下占满一行（开关仍在行内）
  const mobile = useIsMobile();
  const [offsetError, setOffsetError] = useState<string>();
  const [startError, setStartError] = useState<string>();
  const err = (field: string) => (update.error?.code === "validation" && update.error.field === field ? update.error.message : undefined);
  /** 集数偏移会让已入库的文件改名：只接受 0–2000 的整数，非法输入原位提示、不提交；留空为自动 */
  const commitOffset = (raw: string) => {
    const v = raw.trim();
    if (v === "") {
      setOffsetError(undefined);
      save({ episodeOffset: -1 });
      return;
    }
    const n = Number(v);
    if (!/^\d+$/.test(v) || n > 2000) {
      setOffsetError(t("subscription.offsetInvalid"));
      return;
    }
    setOffsetError(undefined);
    save({ episodeOffset: n });
  };
  const save = (patch: SubscriptionPatch) => update.mutate({ id: sub.id, patch });
  /** 起始集：留空或 1 为从头追 */
  const commitStart = (raw: string) => {
    const v = raw.trim();
    if (v !== "" && (!/^\d+$/.test(v) || Number(v) > 3000)) {
      setStartError(t("subscription.startInvalid"));
      return;
    }
    setStartError(undefined);
    save({ startEpisode: v === "" ? 0 : Number(v) });
  };

  return (
        <NestedSections.Provider value={true}>
        <SettingsSection title={t("subscription.matching")}>
          {/* 指定了版本时清晰度与字幕由版本限定，这两项不起作用 */}
          {sub.pinnedVersion == null && (
            <>
            <SettingRow stacked={mobile} label={t("settings.preference.resolution")}>
              <Segmented
                aria-label={t("settings.preference.resolution")}
                value={sub.resolution ?? "default"}
                onChange={(v) => save({ resolution: v === "default" ? "" : v })}
                options={[
                  { value: "default", label: t("subscription.followGlobal") },
                  { value: "2160p", label: "4K" },
                  { value: "1080p", label: "1080P" },
                  { value: "720p", label: "720P" },
                  { value: "any", label: t("settings.preference.resolutionAny") },
                ]}
              />
            </SettingRow>
            <SettingRow stacked={mobile} label={t("settings.preference.subtitle")}>
              <Segmented
                aria-label={t("settings.preference.subtitle")}
                value={sub.subtitle ?? "default"}
                onChange={(v) => save({ subtitle: v === "default" ? "" : v })}
                options={[
                  { value: "default", label: t("subscription.followGlobal") },
                  { value: "zh-Hans", label: t("settings.preference.subtitleHans") },
                  { value: "zh-Hant", label: t("settings.preference.subtitleHant") },
                  { value: "any", label: t("settings.preference.subtitleAny") },
                ]}
              />
            </SettingRow>
            </>
          )}
          {sub.pinnedVersion == null && sub.acceptedDowngrade !== "" && (
            <SettingRow stacked={mobile} label={t("downgrade.row")} hint={t("downgrade.rowHint")}>
              <span className="text-[13px] text-fg-muted">
                {sub.acceptedDowngrade
                  .split(",")
                  .map((tier) => t(`downgrade.tierShort.${tier}` as "downgrade.tierShort.unknown", { defaultValue: tier }))
                  .join("、")}
              </span>
            </SettingRow>
          )}
          {pinnedMode ? (
            <SettingRow label={t("subscription.group")} hint={pinned ? t("pickGroup.current", { label: pinned }) : t("pickGroup.currentAuto")}>
              <Button size="sm" variant="secondary" onClick={() => setSwitching(true)}>
                {t("pickGroup.change")}
              </Button>
              <SwitchGroupDialog sub={sub} open={switching} onOpenChange={setSwitching} />
            </SettingRow>
          ) : (
            <SettingRow stacked={mobile} label={t("subscription.group")} hint={sub.pinnedVersion != null && pinned ? t("pickGroup.current", { label: pinned }) : t("subscription.groupHint")}>
              <GroupSelect sub={sub} onChange={(groupName) => save({ groupName })} />
            </SettingRow>
          )}
          <SettingRow
            label={t("subscription.offset")}
            hint={sub.episodeOffset != null ? t("subscription.offsetHint") : sub.autoOffset == null ? t("subscription.offsetUnknown") : t(sub.offsetSource === "chain" ? "subscription.offsetChain" : "subscription.offsetAuto", { n: sub.autoOffset })}
            error={offsetError ?? err("episodeOffset")}
            htmlFor="sub-offset"
          >
            <CommitInput
              id="sub-offset"
              type="number"
              min={0}
              max={2000}
              className="w-28 text-right mobile:h-11 mobile:w-24"
              placeholder={t("subscription.auto")}
              invalid={!!(offsetError ?? err("episodeOffset"))}
              value={sub.episodeOffset ?? ""}
              onCommit={commitOffset}
            />
          </SettingRow>
          {needsDownloadRange(sub) && (
            <SettingRow stacked={mobile} label={t("subscription.rangePending")} hint={t("subscription.rangeConfirmHint")}>
              <Button size="sm" variant="secondary" disabled={update.isPending} onClick={() => save({ confirmRange: true })}>
                {t(sub.startEpisode || sub.skippedEpisodes ? "subscription.rangeConfirm" : "subscription.rangeAll")}
              </Button>
            </SettingRow>
          )}
          <SettingRow label={t("subscription.startEpisode")} hint={t("subscription.startEpisodeHint")} error={startError ?? err("startEpisode")} htmlFor="sub-start">
            <CommitInput
              id="sub-start"
              type="number"
              min={1}
              className="w-28 text-right mobile:h-11 mobile:w-24"
              placeholder="1"
              invalid={!!(startError ?? err("startEpisode"))}
              value={sub.startEpisode ?? ""}
              onCommit={commitStart}
            />
          </SettingRow>
          <SettingRow stacked={mobile} label={t("subscription.skipped")} hint={t("subscription.skippedHint")} error={err("skippedEpisodes")} htmlFor="sub-skipped">
            <CommitInput
              id="sub-skipped"
              className="w-56 mobile:w-full"
              placeholder={t("subscription.skippedPlaceholder")}
              invalid={!!err("skippedEpisodes")}
              value={sub.skippedEpisodes}
              onCommit={(v) => save({ skippedEpisodes: v })}
            />
          </SettingRow>
          <SettingRow stacked={mobile} label={t("subscription.include")} hint={t("subscription.wordsHint")} error={err("includeWords")} htmlFor="sub-include">
            <CommitInput id="sub-include" className="w-56 mobile:w-full" invalid={!!err("includeWords")} value={sub.includeWords} onCommit={(v) => save({ includeWords: v })} />
          </SettingRow>
          <SettingRow label={t("subscription.includeAny")} hint={t("subscription.includeAnyHint")}>
            <Switch aria-label={t("subscription.includeAny")} checked={sub.includeAny} onCheckedChange={(v) => save({ includeAny: v })} />
          </SettingRow>
          <SettingRow stacked={mobile} label={t("subscription.exclude")} hint={t("subscription.excludeHint")} error={err("excludeWords")} htmlFor="sub-exclude">
            <CommitInput id="sub-exclude" className="w-56 mobile:w-full" invalid={!!err("excludeWords")} value={sub.excludeWords} onCommit={(v) => save({ excludeWords: v })} />
          </SettingRow>
        </SettingsSection>
        <div className="h-6" />
        <SettingsSection title={t("subscription.source")}>
          <SettingRow stacked={mobile} label={t("subscription.keyword")} hint={t("subscription.keywordHint")} error={err("keyword")} htmlFor="sub-keyword">
            <CommitInput id="sub-keyword" className="w-56 mobile:w-full" invalid={!!err("keyword")} value={sub.keyword} onCommit={(v) => save({ keyword: v })} />
          </SettingRow>
          <SettingRow stacked label={t("subscription.customFeed")} hint={sub.feedUrl ? t("subscription.currentFeed", { url: sub.feedUrl }) : t("subscription.customFeedHint")} error={err("feedUrl")} htmlFor="sub-feed">
            <CommitInput id="sub-feed" className="w-full font-mono" placeholder="https://" invalid={!!err("feedUrl")} value={sub.customFeedUrl ?? ""} onCommit={(v) => save({ customFeedUrl: v })} />
          </SettingRow>
        </SettingsSection>
        </NestedSections.Provider>
  );
}

const AUTO = "__auto__";

/** 字幕组下拉：默认「自动（推荐）」，列出该番各字幕组的进度、画质与口碑 */
function GroupSelect({ sub, onChange }: { sub: Subscription; onChange: (group: string) => void }) {
  const { t } = useTranslation();
  const groups = useQuery<GroupSummary[], AppError>({ queryKey: ["release-groups", sub.id], queryFn: () => ipc.listReleaseGroups(sub.id), staleTime: 60_000 });
  const label = (g: GroupSummary) =>
    [
      g.name,
      g.latestEpisode != null ? t("subscription.groupProgress", { n: g.latestEpisode }) : null,
      g.resolutions.join("/") || null,
      g.tier === "a" ? t("subscription.tierA") : null,
    ]
      .filter(Boolean)
      .join(" · ");
  const options = [{ value: AUTO, label: t("subscription.groupAuto") }, ...(groups.data ?? []).map((g) => ({ value: g.name, label: label(g) }))];
  // 旧版本手填、当前资源中已不存在的字幕组也要能显示
  if (sub.groupName && !options.some((o) => o.value === sub.groupName)) options.push({ value: sub.groupName, label: sub.groupName });
  return (
    <div className="flex items-center gap-2 mobile:w-full">
      {groups.isError && (
        // 读取失败时列表不完整，不能当作「只有这些字幕组」：原位提示并可重试
        <Tooltip side="left" content={groups.error.message}>
          <button aria-label={t("subscription.groupsFailed")} className="rounded-md p-1 text-danger hover:bg-surface-3" onClick={() => void groups.refetch()}>
            <AlertCircle className="size-4" />
          </button>
        </Tooltip>
      )}
      <Select
        aria-label={t("subscription.group")}
        className="w-56 mobile:w-full"
        value={sub.groupName || AUTO}
        options={options}
        onChange={(v) => onChange(v === AUTO ? "" : v)}
      />
    </div>
  );
}
