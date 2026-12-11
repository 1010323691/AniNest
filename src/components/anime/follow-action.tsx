import { useState } from "react";
import { Dialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import { PickGroupDialog } from "@/components/anime/pick-group-dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useSettings } from "@/hooks/useSettings";
import { useSubscribe } from "@/hooks/useSubscriptions";
import { sheetOnMobile } from "@/lib/mobile";
import { cn } from "@/lib/utils";
import { airedEps, displayName, type AnimeSummary, type EpisodeRange } from "@/types/anime";

/** 超过这么多集的番，追番前必须选下载范围 */
export const RANGE_REQUIRED_OVER = 25;

/**
 * 追番：集数多的番先选下载范围（取消即不追），指定字幕组模式下再弹选组抽屉，否则直接追番。
 * 返回的 dialog 需要渲染出来
 */
export function useFollowAction(anime: AnimeSummary) {
  const subscribe = useSubscribe();
  const settings = useSettings();
  const [ranging, setRanging] = useState(false);
  const [picking, setPicking] = useState<{ range: EpisodeRange | null } | null>(null);
  const online = settings.data?.general.watchMode === "online";
  const pinned = settings.data?.subscription.selectionMode === "pinnedGroup";
  const follow = (range: EpisodeRange | null) => (pinned ? setPicking({ range }) : subscribe.mutate({ anime, range }));
  return {
    pending: subscribe.isPending,
    run: () => {
      if (online) return subscribe.mutate({ anime, range: null });
      if ((anime.eps ?? 0) > RANGE_REQUIRED_OVER) return setRanging(true);
      follow(null);
    },
    dialog: (
      <>
        {!online && ranging && (
          <RangeDialog
            anime={anime}
            onCancel={() => setRanging(false)}
            onConfirm={(range) => {
              setRanging(false);
              follow(range);
            }}
          />
        )}
        {!online && picking && <PickGroupDialog anime={anime} range={picking.range} open onOpenChange={(v) => !v && setPicking(null)} />}
      </>
    ),
  };
}

type Preset = "all" | "first10" | "last10" | "last20";

/** 选下载范围：快捷按钮或手填起止集；「后 N 集」从已播的最新一集往前数，还没播出的集播出后照常下载 */
function RangeDialog({ anime, onCancel, onConfirm }: { anime: AnimeSummary; onCancel: () => void; onConfirm: (range: EpisodeRange) => void }) {
  const { t } = useTranslation();
  const total = anime.eps ?? 0;
  const aired = airedEps(anime);
  const latest = aired ?? total;
  const presets: Record<Preset, [number, number]> = {
    all: [1, total],
    first10: [1, 10],
    last10: [Math.max(1, latest - 9), total],
    last20: [Math.max(1, latest - 19), total],
  };
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const start = Number(from);
  const end = Number(to);
  const valid = Number.isInteger(start) && Number.isInteger(end) && start >= 1 && end >= start && end <= total;
  const active = (Object.keys(presets) as Preset[]).find((p) => presets[p][0] === start && presets[p][1] === end && from !== "");
  const pick = (p: Preset) => {
    setFrom(String(presets[p][0]));
    setTo(String(presets[p][1]));
  };

  return (
    <Dialog.Root open onOpenChange={(v) => !v && onCancel()}>
      <Dialog.Portal>
        <Dialog.Overlay onClick={(e) => e.stopPropagation()} className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <Dialog.Content
          onClick={(e) => e.stopPropagation()}
          className={cn("fixed top-1/2 left-1/2 z-50 w-[min(440px,90vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in rounded-xl border border-border-strong bg-surface-2 p-6 shadow-pop", sheetOnMobile)}
        >
          <Dialog.Title className="text-base font-semibold mobile:text-[17px]">{t("range.title", { name: displayName(anime) })}</Dialog.Title>
          <Dialog.Description className="mt-2 text-[13px] text-fg-muted mobile:text-sm">
            {aired != null ? t("range.descAiring", { total, aired }) : t("range.desc", { total })}
          </Dialog.Description>
          <div className="mt-4 grid grid-cols-4 gap-2 mobile:grid-cols-2">
            {(Object.keys(presets) as Preset[]).map((p) => (
              <Button key={p} size="sm" variant={active === p ? "primary" : "secondary"} className="mobile:h-11" onClick={() => pick(p)}>
                {t(`range.${p}`)}
              </Button>
            ))}
          </div>
          <div className="mt-4 flex items-center gap-2 text-[13px] mobile:text-sm">
            <span>{t("range.from")}</span>
            <Input type="number" inputMode="numeric" min={1} max={total} value={from} onChange={(e) => setFrom(e.target.value)} className="w-20" aria-label={t("range.fromLabel")} />
            <span>{t("range.to")}</span>
            <Input type="number" inputMode="numeric" min={1} max={total} value={to} onChange={(e) => setTo(e.target.value)} className="w-20" aria-label={t("range.toLabel")} />
            <span>{t("range.unit")}</span>
          </div>
          <p className="mt-3 min-h-4 text-xs text-fg-subtle mobile:text-[13px]">
            {from === "" && to === "" ? t("range.required") : !valid ? t("range.invalid", { total }) : t("range.bounded", { start, end }) + (aired != null && end > aired ? t("range.pending") : "")}
          </p>
          <div className="mt-6 flex justify-end gap-2 mobile:flex-col-reverse mobile:[&>*]:h-12 mobile:[&>*]:w-full mobile:[&>*]:text-base">
            <Button variant="ghost" className="mobile:bg-surface-3" onClick={onCancel}>
              {t("range.cancel")}
            </Button>
            <Button variant="primary" disabled={!valid} onClick={() => onConfirm({ start, end: end >= total ? null : end })}>
              {t("range.confirm")}
            </Button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
