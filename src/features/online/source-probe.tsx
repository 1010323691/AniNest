import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { ArrowDownToLine, Info, Loader2 } from "lucide-react";
import { Popover } from "radix-ui";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { formatSpeed } from "@/lib/format";
import { cn } from "@/lib/utils";
import { isDesktopLocal } from "@/services/runtime";
import { remuxMkv } from "@/features/library/player-route";
import { ipc } from "@/services/ipc";
import type { Candidate, ProbeItem, ProbeSnapshot } from "@/types/online";
import { clientId, newIdemKey, type EpisodeRef } from "./online-store";

function watchFullscreen(change: () => void) {
  document.addEventListener("fullscreenchange", change);
  return () => document.removeEventListener("fullscreenchange", change);
}

// 触屏浏览器全屏的是外层容器，内部播放区才会随方向旋转。
export function useSourcePortal() {
  return useSyncExternalStore(watchFullscreen, sourcePortal, () => undefined);
}

function sourcePortal() {
  const full = document.fullscreenElement;
  return full?.querySelector("[data-player-stage]") ?? full ?? undefined;
}

const sortModes = ["smart", "smoothness", "speed", "size"] as const;
type SortMode = (typeof sortModes)[number];

function sortedIds(rows: Candidate[], snapshot: ProbeSnapshot | null, mode: SortMode) {
  const scores = new Map<string, number>();
  snapshot?.items.forEach((item, index) => {
    if (mode === "smart") scores.set(item.candidateId, -index);
    if (mode === "smoothness") scores.set(item.candidateId, item.margin ?? -1);
    if (mode === "speed") scores.set(item.candidateId, item.rate);
  });
  const score = (row: Candidate) => mode === "size" ? row.size ?? 0 : scores.get(row.id) ?? -Infinity;
  return [...rows].sort((a, b) => score(b) - score(a)).map(row => row.id);
}

/** `settled`：候选列表已查完整；自动测速等它为真才开始，列表还在补全时不反复重测 */
export function useSourceProbe(target: EpisodeRef | null, rows: Candidate[] | undefined, auto: boolean | undefined, settled = true) {
  const [snapshot, setSnapshot] = useState<ProbeSnapshot | null>(null);
  const [running, setRunning] = useState(false);
  const [failed, setFailed] = useState(false);
  const [mode, setMode] = useState<SortMode>("smart");
  const current = useRef<{ id: string; timer?: number } | null>(null);

  function cancel() {
    const job = current.current;
    if (!job) return;
    current.current = null;
    window.clearTimeout(job.timer);
    setSnapshot(old => old?.items.some(i => i.warming) ? { ...old, items: old.items.map(i => ({ ...i, warming: false })) } : old);
    setRunning(false);
    void ipc.cancelSourceProbe(clientId, job.id).catch(() => {});
  }

  function begin(all: boolean) {
    if (!target || !rows?.length || auto == null) return;
    // The host transfers the samples from a completed job to a manual re-test.
    const previous = current.current;
    window.clearTimeout(previous?.timer);
    const job: { id: string; timer?: number } = { id: newIdemKey() };
    current.current = job;
    setSnapshot(null);
    setFailed(false);
    setRunning(true);

    let completed = false;
    async function receive(request: Promise<ProbeSnapshot>) {
      try {
        const result = await request;
        if (current.current !== job) {
          // A cancellation can reach the host before its start request.
          if (!current.current) void ipc.cancelSourceProbe(clientId, job.id).catch(() => {});
          return;
        }
        if (result?.probeId !== job.id || !Array.isArray(result.items)) throw new Error();
        setSnapshot(result);
        completed = result.done;
        setRunning(!result.done);
        // Even unranked samples belong to this picker until selection or dismissal.
        job.timer = window.setTimeout(() => void receive(ipc.getSourceProbe(clientId, job.id)), result.done ? 5000 : 1000);
      } catch {
        if (current.current !== job) return;
        cancel();
        if (previous) void ipc.cancelSourceProbe(clientId, previous.id).catch(() => {});
        if (!completed) {
          // Android releases active probes on backgrounding. Never leave a
          // canceled job's live speeds and spinners on screen after resume.
          setSnapshot(null);
          setFailed(true);
        }
      }
    }
    void receive(ipc.startSourceProbe(target.animeId, target.episodeKey, clientId, all, job.id, isDesktopLocal() || !remuxMkv));
  }

  const settledRows = settled ? rows : undefined;
  useEffect(() => {
    setMode("smart");
    setSnapshot(null);
    setFailed(false);
    if (!target || !settledRows?.length || auto == null) return;
    const start = auto ? window.setTimeout(() => begin(false), 0) : undefined;
    window.addEventListener("pagehide", cancel);
    return () => {
      window.clearTimeout(start);
      window.removeEventListener("pagehide", cancel);
      cancel();
    };
  }, [target, settledRows, auto]);

  const order = sortedIds(rows ?? [], snapshot, mode);
  const { listRef, holdOrder, displayed } = useRankMotion(order, target);
  const byId = new Map(rows?.map(row => [row.id, row]));
  const items = new Map(snapshot?.items.map(item => [item.candidateId, item]));
  return {
    items, mode, apply: setMode, failed, running, snapshot, listRef, holdOrder,
    showPreference: !snapshot?.items.some(item => item.recommended),
    ordered: displayed.map(id => byId.get(id)!).filter(Boolean),
    all: () => begin(true),
    probeId: () => current.current?.id,
  };
}

// Track positions relative to the list, independent of scroll and dialog transforms.
function useRankMotion(order: string[], target: EpisodeRef | null) {
  const listRef = useRef<HTMLUListElement>(null);
  const previous = useRef(new Map<string, number>());
  const [held, setHeld] = useState<string[] | null>(null);
  // A poll between pointerdown and click must not move another source under the finger.
  useEffect(() => {
    const release = () => setHeld(null);
    release();
    window.addEventListener("pointerup", release, true);
    window.addEventListener("pointercancel", release, true);
    window.addEventListener("blur", release);
    return () => {
      window.removeEventListener("pointerup", release, true);
      window.removeEventListener("pointercancel", release, true);
      window.removeEventListener("blur", release);
    };
  }, [target]);

  // While pressed, rows that arrive from a still-running search go to the end instead of reordering.
  const displayed = held ? [...held.filter(id => order.includes(id)), ...order.filter(id => !held.includes(id))] : order;
  useLayoutEffect(() => {
    const list = listRef.current;
    const before = previous.current;
    const after = new Map<string, number>();
    previous.current = after;
    if (!list) return;
    const rows = Array.from(list.querySelectorAll<HTMLElement>(":scope > li[data-source]"));
    for (const row of rows) after.set(row.dataset.source!, row.offsetTop);
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    for (const row of rows) {
      const id = row.dataset.source!;
      const from = before.get(id);
      const to = after.get(id)!;
      if (from == null || from === to || !row.animate) continue;
      const delta = from - to;
      // Rising cards cross in front. Only transform the card, keeping the list height stable.
      const layer = delta > 0 ? 2 : 1;
      row.getAnimations().forEach(animation => animation.cancel());
      row.animate([
        { transform: `translateY(${delta}px)`, zIndex: layer },
        { transform: "translateY(0)", zIndex: layer },
      ], { duration: Math.min(460, 280 + Math.abs(delta) * 0.4), easing: "cubic-bezier(0.22, 1, 0.36, 1)" });
    }
  }, [displayed]);
  return { listRef, displayed, holdOrder: () => setHeld(displayed) };
}

export function ProbeToolbar({ probe, busy, auto }: { probe: ReturnType<typeof useSourceProbe>; busy: boolean; auto: boolean }) {
  const { t } = useTranslation();
  const count = probe.snapshot?.items.filter(item => item.state === "measured" || item.state === "timeout").length ?? 0;
  const warm = probe.snapshot?.items.filter(item => item.warming).length ?? 0;
  const { batch = 0, batches = 0, elapsedSecs = 0 } = probe.snapshot ?? {};
  return (
    <div className="mt-2 space-y-1.5 text-xs text-fg-muted">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <select aria-label={t("probe.sort")} className="h-8 rounded-md bg-surface-3 px-1.5 text-fg"
          value={probe.mode} onChange={event => probe.apply(event.target.value as SortMode)}>
          {sortModes.map(mode => <option key={mode} value={mode}>{t(`probe.${mode}`)}</option>)}
        </select>
        <Button className="ml-auto" variant="secondary" size="sm" disabled={busy || probe.running} onClick={probe.all}>{t("probe.all")}</Button>
      </div>
      <p role="status" className="min-h-4 tabular-nums">
        {probe.failed ? t("probe.failed")
          : probe.running && batch > 0 ? <>{batches > 1 && t("probe.batch", { batch, batches })}{t("probe.progress", { elapsed: elapsedSecs })}</>
          : probe.running ? t("probe.notice")
          : probe.snapshot ? t("probe.progressDone", { count, total: probe.ordered.length })
          : auto ? t("probe.notice") : t("online.pickHint")}
        {warm > 0 && <span className="whitespace-nowrap text-fg-muted"> · {t("probe.warmCount", { count: warm })}</span>}
      </p>
    </div>
  );
}

function health(item: ProbeItem) {
  if (item.complete) return "complete";
  if (item.noProgress) return "quiet";
  if (item.state !== "measured") return item.state;
  if (item.margin == null) return item.ready ? "ready" : "measured";
  if (item.margin >= 3) return "excellent";
  if (item.margin >= 1.5) return "smooth";
  if (item.margin >= 1) return "fair";
  return "slow";
}

const tones: Record<string, string> = {
  excellent: "bg-[#e4f1ed] text-[#32665c] dark:bg-[#233c39] dark:text-[#a4d4c7]",
  smooth: "bg-[#e7eff9] text-[#405e84] dark:bg-[#29374b] dark:text-[#b5ccea]",
  fair: "bg-[#f6ede3] text-[#795a3a] dark:bg-[#41352c] dark:text-[#e6c6a5]",
  slow: "bg-orange-100 text-orange-800 dark:bg-orange-950 dark:text-orange-200",
};

export function ProbeDetails({ item, fallback, title }: { item?: ProbeItem; fallback?: "pending" | "skipped"; title: string }) {
  const { t } = useTranslation();
  const status = item ? health(item) : fallback;
  if (!status) return null;
  const speed = item && item.rate > 0 ? formatSpeed(item.rate) : null;
  const active = item?.state === "testing" || status === "connecting";
  const pill = cn("inline-flex min-h-5 items-center gap-1 rounded-md px-1.5 py-0.5 text-xs leading-4 tabular-nums",
    tones[status] ?? "bg-surface-3 text-fg-muted");
  const label = <>{active && <Loader2 className="size-3 shrink-0 animate-spin motion-reduce:animate-none" aria-hidden />}
    {item?.warming && <ArrowDownToLine className="size-3 shrink-0" aria-hidden />}
    <span>{t(`probe.${status}`)}</span>{speed && <span>{speed}</span>}</>;
  if (!item || status === "skipped" || status === "pending" || (active && !speed && item.peers === 0)) {
    return <span className={pill}>{label}</span>;
  }
  const facts = [
    ...(item.warming ? [[t("probe.warm"), t("probe.enabled")]] : []),
    [t("probe.average"), speed ?? "—"],
    ...(item.uploadRate != null && item.state !== "history" ? [[t("probe.upload"), formatSpeed(item.uploadRate)]] : []),
    [t("probe.connections"), String(item.peers)],
    [t("probe.seeds"), String(item.seeds)],
    [t("probe.margin"), item.margin == null ? "—" : `${item.margin.toFixed(1)}×`],
    [t("probe.first"), item.firstMs == null ? "—" : `${(item.firstMs / 1000).toFixed(1)} s`],
    [t("probe.age"), item.ageSecs == null ? t("probe.live") : t("probe.secondsAgo", { count: item.ageSecs })],
  ];
  return (
    <Popover.Root>
      <Popover.Trigger asChild>
        <button type="button" aria-label={`${t("probe.details", { title })} · ${t(`probe.${status}`)}${speed ? ` · ${speed}` : ""}${item.warming ? ` · ${t("probe.warm")}` : ""}`}
          className={cn(pill, "relative z-10 cursor-pointer focus-visible:outline-2 focus-visible:outline-accent")}>
          {label}<Info className="size-3 shrink-0" aria-hidden />
        </button>
      </Popover.Trigger>
      <Popover.Portal container={sourcePortal()}>
        <Popover.Content data-probe-details="" aria-label={t("probe.details", { title })} align="end" sideOffset={6} collisionPadding={8}
          className="z-[70] max-h-[var(--radix-popover-content-available-height)] w-60 max-w-[90vw] overflow-auto rounded-xl border border-border bg-surface-2 p-4 text-[13px] text-fg shadow-pop">
          <p className="mb-2 truncate font-medium">{title}</p>
          <dl className="grid grid-cols-[1fr_auto] gap-x-2 gap-y-1 tabular-nums">
            {facts.map(([label, value]) => <div key={label} className="contents"><dt className="text-fg-muted">{label}</dt><dd>{value}</dd></div>)}
          </dl>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
