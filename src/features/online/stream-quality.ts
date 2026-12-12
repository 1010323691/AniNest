import { useEffect, type RefObject } from "react";
import { ipc } from "@/services/ipc";
import { clientId } from "./online-store";

// Flush before player-state releases the lease, including on episode changes.
const reporters = new Map<string, () => void>();

export function flushStreamQuality(playbackId: string) {
  reporters.get(playbackId)?.();
}

export function useStreamQuality(video: RefObject<HTMLVideoElement | null>, playbackId: string, enabled: boolean) {
  useEffect(() => {
    const el = video.current;
    if (!enabled || !el) return;
    let waits = 0;
    let waitMs = 0;
    let playedMs = 0;
    let last = performance.now();
    let phase: "idle" | "playing" | "waiting" = "idle";
    let lastReport = 0;

    function account() {
      const now = performance.now();
      if (phase === "playing") playedMs += now - last;
      if (phase === "waiting") waitMs += now - last;
      last = now;
    }
    function report() {
      account();
      if (!playedMs || playedMs + waitMs === lastReport) return;
      lastReport = playedMs + waitMs;
      void ipc.reportStreamQuality(clientId, playbackId, waits, Math.round(waitMs), Math.round(playedMs)).catch(() => {});
    }
    const playing = () => {
      account();
      phase = "playing";
    };
    const waiting = () => {
      // Loading the first frame, paused buffering and seeks are not stalls.
      if (phase !== "playing" || el.paused || el.seeking || el.ended) return;
      account();
      waits++;
      phase = "waiting";
    };
    const idle = () => {
      account();
      phase = "idle";
    };
    const stop = () => {
      idle();
      report();
    };
    if (!el.paused && !el.seeking && el.readyState >= HTMLMediaElement.HAVE_FUTURE_DATA) playing();
    el.addEventListener("playing", playing);
    el.addEventListener("waiting", waiting);
    el.addEventListener("seeking", idle);
    const stops = ["pause", "ended", "error", "emptied"];
    for (const event of stops) el.addEventListener(event, stop);
    reporters.set(playbackId, stop);
    const timer = window.setInterval(report, 15_000);
    return () => {
      stop();
      reporters.delete(playbackId);
      window.clearInterval(timer);
      el.removeEventListener("playing", playing);
      el.removeEventListener("waiting", waiting);
      el.removeEventListener("seeking", idle);
      for (const event of stops) el.removeEventListener(event, stop);
    };
  }, [enabled, playbackId, video]);
}
