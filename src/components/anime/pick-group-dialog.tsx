import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Dialog } from "radix-ui";
import { AlertCircle, Info, Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { GroupVersionList, type GroupPick } from "@/components/anime/group-version-list";
import { useConfirmSubscribe, useSwitchGroup } from "@/hooks/useSubscriptions";
import { ipc } from "@/services/ipc";
import { sheetOnMobile } from "@/lib/mobile";
import { cn } from "@/lib/utils";
import type { AppError } from "@/types/app";
import { displayName, type AnimeSummary, type DraftStatus, type EpisodeRange, type GroupSummary, type Subscription } from "@/types/anime";

interface PickerProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description: string;
  /** 还在搜索资源 */
  searching: boolean;
  error?: string | null;
  notice?: string | null;
  groups: GroupSummary[];
  initial: GroupPick | null;
  confirmLabel: string;
  autoLabel: string;
  pending: boolean;
  onConfirm: (pick: GroupPick | null) => void;
}

/** 选字幕组与版本的弹窗外壳：追番前挑选与中途更换共用 */
function GroupPicker({ open, onOpenChange, title, description, searching, error, notice, groups, initial, confirmLabel, autoLabel, pending, onConfirm }: PickerProps) {
  const { t } = useTranslation();
  const [pick, setPick] = useState<GroupPick | null>(initial);
  // 当前指定的版本已不在列表里时视同未选
  const valid = pick && groups.some((g) => g.name === pick.group && g.versions.some((v) => v.key === pick.version)) ? pick : null;
  return (
    <Dialog.Root open={open} onOpenChange={(v) => !pending && onOpenChange(v)}>
      <Dialog.Portal>
        {/* 弹窗在卡片的链接内渲染：点击事件沿组件树冒泡会触发卡片跳转 */}
        <Dialog.Overlay onClick={(e) => e.stopPropagation()} className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <Dialog.Content
          onClick={(e) => e.stopPropagation()}
          className={cn("fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[min(600px,94vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in flex-col rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop", sheetOnMobile, "mobile:overflow-hidden mobile:px-4 mobile:pt-5")}
        >
          <Dialog.Title className="text-base font-semibold mobile:text-[17px]">{title}</Dialog.Title>
          <Dialog.Description className="mt-1 text-[13px] text-fg-muted">{description}</Dialog.Description>
          <div className="mt-4 min-h-0 flex-1 overflow-y-auto">
            {searching ? (
              <div className="flex flex-col gap-3">
                <p className="flex items-center gap-2 text-[13px] text-fg-muted">
                  <Loader2 className="size-4 animate-spin" />
                  {t("pickGroup.searching")}
                </p>
                {Array.from({ length: 3 }, (_, i) => (
                  <Skeleton key={i} className="h-24 rounded-lg" />
                ))}
              </div>
            ) : (
              <div className="flex flex-col gap-3">
                {error && (
                  <p className="flex items-start gap-2 rounded-md bg-danger-soft px-3 py-2 text-[13px] text-danger">
                    <AlertCircle className="mt-0.5 size-4 shrink-0" />
                    {error}
                  </p>
                )}
                {notice && (
                  <p className="flex items-start gap-2 rounded-md bg-surface-3 px-3 py-2 text-[13px] text-fg-muted">
                    <Info className="mt-0.5 size-4 shrink-0" />
                    {notice}
                  </p>
                )}
                {groups.length ? (
                  <GroupVersionList groups={groups} value={valid} onChange={setPick} disabled={pending} />
                ) : (
                  !error && <p className="py-8 text-center text-[13px] text-fg-subtle">{t("pickGroup.empty")}</p>
                )}
              </div>
            )}
          </div>
          <div className="mt-5 flex flex-wrap items-center justify-end gap-2 mobile:mt-3 mobile:[&>*]:h-12 mobile:[&>*]:text-base">
            <Button variant="ghost" className="mr-auto mobile:mr-0 mobile:w-full mobile:h-11" disabled={searching || pending} onClick={() => onConfirm(null)}>
              {autoLabel}
            </Button>
            <Button variant="secondary" className="mobile:flex-1" disabled={pending} onClick={() => onOpenChange(false)}>
              {t("pickGroup.cancel")}
            </Button>
            <Button variant="primary" className="mobile:flex-1" disabled={!valid} loading={pending} onClick={() => valid && onConfirm(valid)}>
              {confirmLabel}
            </Button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** 指定字幕组模式下点「追番」：先建草稿并搜索资源，选定字幕组与版本后确认才算追番；关闭即放弃 */
export function PickGroupDialog({ anime, range = null, open, onOpenChange }: { anime: AnimeSummary; range?: EpisodeRange | null; open: boolean; onOpenChange: (open: boolean) => void }) {
  const { t } = useTranslation();
  const confirm = useConfirmSubscribe();
  const [draft, setDraft] = useState<number | null>(null);
  const [prepareError, setPrepareError] = useState<string | null>(null);
  const confirmed = useRef(false);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    confirmed.current = false;
    setDraft(null);
    setPrepareError(null);
    ipc.prepareSubscribe(anime.id).then(
      (r) => {
        // 已取消的这次不删草稿：重新打开（含 StrictMode 二次执行）会复用同一个草稿，放置的由后台过期清理
        if (cancelled) return;
        // 已经在追（例如另一个窗口刚追上）：不再弹出选择
        if (r.followed) onOpenChange(false);
        else setDraft(r.draftId);
      },
      (e: AppError) => !cancelled && setPrepareError(e.message),
    );
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, anime.id]);

  const status = useQuery<DraftStatus, AppError>({
    queryKey: ["draft-status", draft],
    queryFn: () => ipc.draftStatus(draft!),
    enabled: open && draft != null,
    // 首次搜索完成前每两秒看一次（事件也会触发刷新）
    refetchInterval: (q) => (q.state.data?.checked ? false : 2000),
  });

  const close = (v: boolean) => {
    if (v) return;
    if (draft != null && !confirmed.current) void ipc.cancelSubscribe(draft);
    onOpenChange(false);
  };

  const searching = !prepareError && (draft == null || !status.data?.checked);
  return (
    <GroupPicker
      key={draft ?? "new"}
      open={open}
      onOpenChange={close}
      title={t("pickGroup.title", { name: displayName(anime) })}
      description={t("pickGroup.desc")}
      searching={searching}
      error={prepareError ?? status.error?.message ?? status.data?.error}
      notice={status.data?.notice}
      groups={status.data?.groups ?? []}
      initial={null}
      confirmLabel={t("pickGroup.confirm")}
      autoLabel={t("pickGroup.useAuto")}
      pending={confirm.isPending}
      onConfirm={(pick) => {
        if (draft == null) return;
        confirm.mutate(
          {
            draftId: draft,
            group: pick?.group ?? null,
            version: pick?.version ?? null,
            range,
          },
          {
            onSuccess: () => {
              confirmed.current = true;
              onOpenChange(false);
            },
          },
        );
      }}
    />
  );
}

/** 追番中途更换字幕组：已下载完成的集保留，其余的集改用新选的字幕组 */
export function SwitchGroupDialog({ sub, open, onOpenChange }: { sub: Subscription; open: boolean; onOpenChange: (open: boolean) => void }) {
  const { t } = useTranslation();
  const switchGroup = useSwitchGroup();
  const groups = useQuery<GroupSummary[], AppError>({
    queryKey: ["release-groups", sub.id],
    queryFn: () => ipc.listReleaseGroups(sub.id),
    enabled: open,
    staleTime: 60_000,
  });
  const initial = sub.groupName && sub.pinnedVersion != null ? { group: sub.groupName, version: sub.pinnedVersion } : null;
  return (
    <GroupPicker
      key={`${open}`}
      open={open}
      onOpenChange={onOpenChange}
      title={t("pickGroup.switchTitle")}
      description={t("pickGroup.switchDesc")}
      searching={groups.isPending}
      error={groups.error?.message}
      groups={groups.data ?? []}
      initial={initial}
      confirmLabel={t("pickGroup.confirmSwitch")}
      autoLabel={t("pickGroup.switchAuto")}
      pending={switchGroup.isPending}
      onConfirm={(pick) =>
        switchGroup.mutate(
          {
            id: sub.id,
            group: pick?.group ?? null,
            version: pick?.version ?? null,
          },
          { onSuccess: () => onOpenChange(false) },
        )
      }
    />
  );
}
