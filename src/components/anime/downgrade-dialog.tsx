import { useEffect, useState } from "react";
import { Dialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { UnfollowDialog } from "@/components/anime/unfollow-dialog";
import { useSettings } from "@/hooks/useSettings";
import { useAcceptDowngrade, useDowngradeOffer, useFollowWatch, useSubscriptions, useUnsubscribe } from "@/hooks/useSubscriptions";
import { sheetOnMobile } from "@/lib/mobile";
import { cn } from "@/lib/utils";
import { displayName, type Subscription } from "@/types/anime";

/** 集号列表写成「2–3, 7」 */
function episodeRanges(list: number[]): string {
  const out: [number, number][] = [];
  for (const n of list) {
    const last = out.at(-1);
    if (last && n === last[1] + 1) last[1] = n;
    else out.push([n, n]);
  }
  return out.map(([a, b]) => (a === b ? String(a) : `${a}–${b}`)).join(", ");
}

/**
 * 追番后首次搜索完成，按当前要求有集找不到版本、接受降级能补上时弹窗：只能接受降级或取消追番。
 * 关掉弹窗不算决定：别处不再弹，下次进入这部番的详情页时还会提示
 */
export function DowngradePrompt({ sub }: { sub: Subscription | null }) {
  const { t } = useTranslation();
  const query = useDowngradeOffer(sub);
  const offer = query.data;
  const settings = useSettings().data;
  const accept = useAcceptDowngrade();
  const unsubscribe = useUnsubscribe();
  const [dismissed, setDismissed] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const id = sub?.id;
  // 首次检查不需要降级、接受降级或取消追番后，别的页面不再为它弹窗
  const settled = query.isSuccess && !offer;
  useEffect(() => {
    if (id != null && (settled || accept.isSuccess || unsubscribe.isSuccess)) useFollowWatch.getState().remove(id);
  }, [id, settled, accept.isSuccess, unsubscribe.isSuccess]);
  if (!sub || !offer) return null;

  const resolution = sub.resolution ?? settings?.subscription.preferredResolution;
  const subtitle = sub.subtitle ?? settings?.subscription.subtitleLanguage;
  const prefs = [
    resolution === "any" ? t("settings.preference.resolutionAny") : resolution === "2160p" ? "4K" : resolution?.toUpperCase(),
    subtitle === "zh-Hans" ? t("settings.preference.subtitleHans") : subtitle === "zh-Hant" ? t("settings.preference.subtitleHant") : t("settings.preference.subtitleAny"),
  ]
    .filter(Boolean)
    .join(" · ");
  const busy = accept.isPending || unsubscribe.isPending;

  return (
    <>
      <Dialog.Root
        open={!dismissed && !confirming}
        onOpenChange={(v) => {
          if (busy || v) return;
          setDismissed(true);
          useFollowWatch.getState().remove(sub.id);
        }}
      >
        <Dialog.Portal>
          <Dialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
          <Dialog.Content className={cn("fixed top-1/2 left-1/2 z-50 w-[min(480px,90vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop", sheetOnMobile)}>
            <Dialog.Title className="text-base font-semibold mobile:text-[17px]">{t("downgrade.title", { name: displayName(sub.anime), count: offer.missing.length })}</Dialog.Title>
            <Dialog.Description className="mt-2 text-[13px] text-fg-muted mobile:text-sm">
              {t("downgrade.desc", { needed: offer.needed, missing: episodeRanges(offer.missing), prefs, fillable: episodeRanges(offer.fillable) })}
              {offer.fillable.length < offer.missing.length && ` ${t("downgrade.descPartial")}`}
            </Dialog.Description>
            <div className="mt-4 rounded-lg bg-surface-3 px-3 py-2.5 text-[13px] mobile:text-sm">
              <div className="text-fg-muted">{t("downgrade.tiersLabel")}</div>
              <ul className="mt-1 list-disc pl-5">
                {offer.tiers.map((tier) => (
                  <li key={tier}>{t(`downgrade.tier.${tier}` as "downgrade.tier.unknown", { defaultValue: tier })}</li>
                ))}
              </ul>
            </div>
            <p className="mt-3 text-xs text-fg-subtle mobile:text-[13px]">{t("downgrade.persistHint")}</p>
            <div className="mt-6 flex justify-end gap-2 mobile:flex-col-reverse mobile:[&>*]:h-12 mobile:[&>*]:w-full mobile:[&>*]:text-base">
              <Button variant="ghost" className="text-danger mobile:bg-surface-3" disabled={busy} onClick={() => setConfirming(true)}>
                {t("downgrade.unfollow")}
              </Button>
              <Button variant="primary" loading={accept.isPending} disabled={busy} onClick={() => accept.mutate({ id: sub.id, tiers: offer.tiers })}>
                {t("downgrade.accept")}
              </Button>
            </div>
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
      <UnfollowDialog
        name={displayName(sub.anime)}
        open={confirming}
        onOpenChange={setConfirming}
        pending={unsubscribe.isPending}
        onConfirm={(opts) => {
          void unsubscribe.mutateAsync({ sub, deleteLibrary: opts?.deleteLibrary }).then(
            () => {
              setDismissed(true);
              setConfirming(false);
            },
            () => {},
          );
        }}
      />
    </>
  );
}

/** 在其他页面点了追番：首次搜索完成后同样提示（这部番的详情页由详情页自己提示，不重复） */
export function FollowDowngradePrompts({ pathname }: { pathname: string }) {
  const ids = useFollowWatch((s) => s.ids);
  const subs = useSubscriptions().data;
  if (!ids.length || !subs) return null;
  return (
    <>
      {subs
        .filter((s) => ids.includes(s.id) && pathname !== `/anime/${s.animeId}`)
        .map((s) => (
          <DowngradePrompt key={s.id} sub={s} />
        ))}
    </>
  );
}
