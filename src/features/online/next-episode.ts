import { playbackPaused } from "./stream-sync";
import { useEffect, useRef, useState, type RefObject } from "react";
import { ipc } from "@/services/ipc";
import type { Candidate, LeaseView, PlayCatalog } from "@/types/online";
import { browserCanPlay } from "./online-media";
import { clientId, newIdemKey, type EpisodeRef, type OnlineSession } from "./online-store";

const group = (c: Candidate) => c.group?.trim().toLowerCase();
function sameRelease(current: Candidate, rows: Candidate[]) {
  const score = (c: Candidate) =>
    Number(c.subtitle === current.subtitle) * 8 + Number(c.subFormat === current.subFormat) * 4
    + Number(c.resolution === current.resolution) * 2 + Number(c.codec === current.codec);
  return rows.filter(c => c.trusted && c.matchState !== "needsReview" && group(c) === group(current)
    && (c.matchState === "single" || c.id === current.id))
    .sort((a, b) => score(b) - score(a))[0];
}

function ahead(video: HTMLVideoElement) {
  const ranges = video.buffered;
  for (let i = 0; i < ranges.length; i++) {
    if (ranges.start(i) <= video.currentTime && video.currentTime <= ranges.end(i)) return ranges.end(i) - video.currentTime;
  }
  return 0;
}

const playable = (l: LeaseView) => (l.phase === "ready" || l.phase === "complete") && !!l.file && browserCanPlay(l.file.path);
// The foreground player can finish metadata lookup and buffering on the same lease.
const transferable = (l: LeaseView) => playable(l) ||
  ((l.phase === "metadata" || l.phase === "buffering") && !l.reason && (!l.file || browserCanPlay(l.file.path)));
const release = (l: LeaseView) => ipc.releaseStream(l.playbackId, clientId).catch(() => {});

/** Only the current video can start a preload. A preloaded lease never mounts a player or writes progress. */
export function useNextEpisode(session: OnlineSession | null, catalog: PlayCatalog | undefined,
  video: RefObject<HTMLVideoElement | null>, enabled: boolean) {
  const takeNext = useRef<((ref: EpisodeRef, active: () => boolean) => Promise<OnlineSession | undefined>) | null>(null);
  const [status, setStatus] = useState<"nextBuffering" | "nextReady" | null>(null);
  const current = catalog?.episodes.find(e => e.key === session?.ref.episodeKey);
  const next = current?.kind === "ep" && catalog?.episodes.find(e => e.kind === "ep" && e.aired && e.number > current.number);
  const key = next && !next.localMediaId && next.number === current.number + 1 ? next.key : null;

  useEffect(() => {
    setStatus(null);
    const candidate = session?.candidate;
    if (!enabled || !key || !session || !candidate || !group(candidate)) return;
    const { animeId, animeTitle } = session.ref;
    let live = true;
    let pending: OnlineSession | null = null;
    let creating: Promise<void> | undefined;
    let taking: (() => boolean) | undefined;
    let timer: number;
    let attempts = 0;
    // Seconds the current video must have buffered before a preload starts.
    // Raised after the preload starved the current episode.
    let need = 12;
    const schedule = (ms: number) => {
      window.clearTimeout(timer);
      if (live) timer = window.setTimeout(() => void poll().catch(() => {
        if (!live || taking?.()) return;
        void discard();
        retry();
      }), ms);
    };
    // A slow or briefly empty swarm recovers, and the current episode often
    // finishes downloading later. Keep trying for the whole episode, backing off.
    const retry = () => schedule(Math.min(60000, 15000 * attempts));
    const discard = () => {
      if (!live || !pending) return;
      const lease = pending.lease;
      pending = null;
      setStatus(null);
      return release(lease);
    };
    const watch = (lease: LeaseView) => {
      if (!transferable(lease)) {
        void discard();
        return retry();
      }
      setStatus(playable(lease) ? "nextReady" : "nextBuffering");
      schedule(playable(lease) ? 10000 : 1500);
    };

    // Both the timer and an early Next click join this one lookup and create request.
    const start = async () => {
      window.clearTimeout(timer);
      attempts++;
      let target = await ipc.getEpisodeTarget(animeId, key);
      if (!live || target.kind !== "candidates") return;
      let chosen = sameRelease(candidate, target.candidates);
      // Other sources are still being searched on the host: follow its progress
      // until the same release shows up or the lookup completes. Once the user
      // has pressed Next, stop waiting and let the source picker take over.
      while (!chosen && target.kind === "candidates" && target.pending && !taking) {
        await new Promise(resolve => window.setTimeout(resolve, 1000));
        if (!live) return;
        target = await ipc.getEpisodeTarget(animeId, key);
        if (!live || target.kind !== "candidates") return;
        chosen = sameRelease(candidate, target.candidates);
      }
      if (!chosen) {
        if (!taking?.()) retry();
        return;
      }
      const result = await ipc.createStream(animeId, key, chosen.id, clientId, newIdemKey());
      if (result.kind !== "stream") return;
      if (!live) return release(result.lease);
      pending = { ref: { animeId, animeTitle, episodeKey: key }, candidate: chosen, candidateId: chosen.id, lease: result.lease };
      watch(result.lease);
    };
    // Share only an in-flight operation. A failed lookup or expired preload
    // must never pin a rejected/empty result to this episode.
    const ensure = () => creating ??= start().finally(() => { creating = undefined; });
    const poll = async () => {
      if (!live) return;
      const v = video.current;
      const held = pending;
      if (!held) {
        if (!v || v.paused || v.ended || v.seeking || v.currentTime < 2 || !Number.isFinite(v.duration) || ahead(v) + 0.5 < Math.min(need, v.duration - v.currentTime)) {
          schedule(1000);
          return;
        }
        return ensure();
      }
      // Never drop a lease that the user is actively transferring to the foreground.
      if (taking?.()) return schedule(1500);
      if (v && !playbackPaused(v) && !v.ended && !v.seeking && ahead(v) < 2 && v.duration - v.currentTime > 4 && held.lease.phase !== "complete") {
        void discard();
        need = Math.min(60, need * 2);
        return retry();
      }
      const lease = await ipc.streamHeartbeat(held.lease.playbackId, clientId);
      if (!live || pending !== held || taking?.()) return;
      held.lease = lease;
      watch(lease);
    };

    takeNext.current = async (ref, active) => {
      if (!live || ref.animeId !== animeId || ref.episodeKey !== key || !active()) return;
      taking = active;
      try {
        // One foreground retry if the background request failed during the
        // handoff or the previous player was still releasing its slot.
        for (let attempt = 0; attempt < 2 && live && active(); attempt++) {
          try {
            if (!pending) {
              setStatus("nextBuffering");
              await ensure();
            }
            const held = pending;
            if (!held || !live || !active()) return;
            const [local, lease] = await Promise.all([
              ipc.localEpisodeAvailable(animeId, key),
              ipc.streamHeartbeat(held.lease.playbackId, clientId),
            ]);
            if (!live || !active() || pending !== held || local) return;
            if (transferable(lease)) {
              window.clearTimeout(timer);
              pending = null;
              return { ...held, ref, lease };
            }
          } catch {
            if (!live || !active()) return;
          }
          await discard();
        }
      } finally {
        if (taking === active) {
          taking = undefined;
          if (live && !pending) setStatus(null);
        }
      }
    };
    const stop = () => {
      if (!live) return;
      takeNext.current = null;
      window.clearTimeout(timer);
      void discard();
      live = false;
    };
    schedule(1000);
    window.addEventListener("pagehide", stop);
    return () => {
      window.removeEventListener("pagehide", stop);
      stop();
    };
  }, [session, key, video, enabled]);

  const take = (ref: EpisodeRef, active: () => boolean) => takeNext.current?.(ref, active);
  return { take, status };
}
