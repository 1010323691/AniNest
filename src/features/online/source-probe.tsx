import { useEffect, useRef, useState } from "react";
import { Info } from "lucide-react";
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

export function useSourceProbe(target: EpisodeRef | null, rows: Candidate[] | undefined, auto: boolean | undefined) {
  const [snapshot, setSnapshot] = useState<ProbeSnapshot | null>(null);
  const [running, setRunning] = useState(false);
  const [failed, setFailed] = useState(false);
  const [mode, setMode] = useState<SortMode>("smart");
  const [order, setOrder] = useState<string[]>([]);
  const [deferred, setDeferred] = useState(false);
  const interacted = useRef(false);
  const current = useRef<{ id: string; timer?: number } | null>(null);

  function cancel() {
    const job = current.current;
    if (!job) return;
    current.current = null;
    window.clearTimeout(job.timer);
    setRunning(false);
    void ipc.cancelSourceProbe(clientId, job.id).catch(() => {});
  }

  function begin(all: boolean) {
    if (!target || !rows?.length || auto == null) return;
    cancel();
    const candidates = rows;
    const job: { id: string; timer?: number } = { id: newIdemKey() };
    current.current = job;
    setSnapshot(null);
    setFailed(false);
    setRunning(true);
    setDeferred(false);

    async function receive(request: Promise<ProbeSnapshot>) {
      try {
        const result = await request;
        if (current.current !== job) {
          // A cancellation can reach the host before its start request.
          void ipc.cancelSourceProbe(clientId, job.id).catch(() => {});
          return;
        }
        if (result?.probeId !== job.id || !Array.isArray(result.items)) throw new Error();
        setSnapshot(result);
        if (result.done) {
          setRunning(false);
          if (interacted.current) setDeferred(true);
          else setOrder(sortedIds(candidates, result, "smart"));
        } else {
          job.timer = window.setTimeout(() => void receive(ipc.getSourceProbe(clientId, job.id)), 1000);
        }
      } catch {
        if (current.current !== job) return;
        cancel();
        setFailed(true);
      }
    }
    void receive(ipc.startSourceProbe(target.animeId, target.episodeKey, clientId, all, job.id, isDesktopLocal() || !remuxMkv));
  }

  useEffect(() => {
    interacted.current = false;
    setMode("smart");
    setSnapshot(null);
    setDeferred(false);
    setFailed(false);
    setOrder([]);
    if (!target || !rows?.length || auto == null) return;
    const start = auto ? window.setTimeout(() => begin(false), 0) : undefined;
    window.addEventListener("pagehide", cancel);
    return () => {
      window.clearTimeout(start);
      window.removeEventListener("pagehide", cancel);
      cancel();
    };
  }, [target, rows, auto]);

  const touch = () => { interacted.current = true; };
  const apply = (next: SortMode) => {
    touch();
    setOrder(sortedIds(rows ?? [], snapshot, next));
    setMode(next);
    setDeferred(false);
  };
  const byId = new Map(rows?.map(row => [row.id, row]));
  const items = new Map(snapshot?.items.map(item => [item.candidateId, item]));
  return {
    items, mode, touch, apply, deferred, failed, running, snapshot,
    showPreference: !snapshot?.items.some(item => item.recommended),
    ordered: order.length && order.every(id => byId.has(id)) ? order.map(id => byId.get(id)!) : rows ?? [],
    all: () => begin(true),
    take: () => {
      const job = current.current;
      return { probeId: job?.id, release: () => { if (current.current === job) cancel(); } };
    },
  };
}

export function ProbeToolbar({ probe, busy, auto }: { probe: ReturnType<typeof useSourceProbe>; busy: boolean; auto: boolean }) {
  const { t } = useTranslation();
  const count = probe.snapshot?.items.filter(item => item.state === "measured" || item.state === "timeout").length ?? 0;
  return (
    <div className="mt-1.5 text-xs text-fg-muted">
      <div className="flex flex-wrap items-center justify-between gap-x-2">
        <select aria-label={t("probe.sort")} className="h-8 rounded-md bg-surface-3 px-1.5 text-fg"
          value={probe.mode} onChange={event => probe.apply(event.target.value as SortMode)}>
          {sortModes.map(mode => <option key={mode} value={mode}>{t(`probe.${mode}`)}</option>)}
        </select>
        {probe.running && <span role="status">{t("probe.progress", { count })}</span>}
        {probe.deferred && <Button variant="ghost" size="sm" onClick={() => probe.apply(probe.mode)}>{t("probe.update")}</Button>}
        <Button variant="ghost" size="sm" disabled={busy} onClick={probe.all}>{t("probe.all")}</Button>
      </div>
      <p>{probe.failed ? t("probe.failed") : auto || probe.running || probe.snapshot ? t("probe.notice") : t("online.pickHint")}</p>
    </div>
  );
}

function health(item: ProbeItem) {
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

export function ProbeDetails({ item, title }: { item: ProbeItem; title: string }) {
  const { t } = useTranslation();
  const status = health(item);
  const speed = item.rate > 0 ? formatSpeed(item.rate) : "—";
  const facts = [
    [t("probe.speed"), speed],
    [t("probe.connections"), String(item.peers)],
    [t("probe.seeds"), String(item.seeds)],
    [t("probe.margin"), item.margin == null ? "—" : `${item.margin.toFixed(1)}×`],
    [t("probe.first"), item.firstMs == null ? "—" : `${(item.firstMs / 1000).toFixed(1)} s`],
    [t("probe.age"), item.ageSecs == null ? t("probe.live") : t("probe.secondsAgo", { count: item.ageSecs })],
  ];
  return (
    <Popover.Root>
      <Popover.Trigger asChild>
        <button aria-label={t("probe.details", { title })} className={cn(
          "relative inline-flex h-5 shrink-0 items-center gap-1 rounded-md px-1.5 text-[11px] tabular-nums after:absolute after:-inset-y-2",
          tones[status] ?? "bg-surface-3 text-fg-muted",
        )}>
          {t(`probe.${status}`)}
          {item.rate > 0 && <span className="hidden @[280px]:inline">{speed}</span>}
          <Info className="size-3" aria-hidden />
        </button>
      </Popover.Trigger>
      <Popover.Portal container={document.fullscreenElement ?? undefined}>
        <Popover.Content aria-label={t("probe.details", { title })} align="end" sideOffset={6} collisionPadding={8}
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
