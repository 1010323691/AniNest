import { invoke } from "@tauri-apps/api/core";
import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import type { SubtitleTrack } from "@/types/library";
import { isAndroid } from "@/services/runtime";
import { newIdemKey } from "./online-store";

interface Track { id: string; label: string; audio: boolean; selected: boolean }
interface Snapshot {
  id: string; tracks?: Track[]; time: number; duration: number; buffer: number;
  state: number; seekId: number; paused: boolean; error: number;
}

// Fullscreen belongs to the player page, including while a stream is loading
// or being replaced. Its lifetime is independent of the native decoder.
export function useAndroidFullscreen(fullscreen: boolean) {
  useLayoutEffect(() => {
    if (!isAndroid || !fullscreen) return;
    const set = (value: boolean) =>
      invoke<void>("api", { cmd: "android_media", args: { action: "fullscreen", value } }).catch(() => {});
    void set(true);
    return () => { void set(false); };
  }, [fullscreen]);
}

/**
 * Use the existing video node as the event target for the shared gesture,
 * controls, streaming and progress hooks. No bytes go through JS or WebView.
 * Each binding is scoped to one source generation, including retries.
 */
export function useAndroidMedia(video: RefObject<HTMLVideoElement | null>, url: string | null,
  auto: boolean, subtitles: SubtitleTrack[], selected: string, onTracks: (tracks: SubtitleTrack[]) => void) {
  const [audio, setAudio] = useState<Track[]>([]);
  const selectedRef = useRef(selected);
  const control = useRef<(action: string, args: object) => void>(() => {});
  useLayoutEffect(() => {
    const el = video.current;
    if (!isAndroid || !url || !el) return;
    const id = newIdemKey();
    let live = true, paused = true, ended = false, ready = 0, time = 0, buffer = 0;
    let duration = NaN, rate = el.playbackRate, volume = el.volume, muted = el.muted;
    let error = 0, seeking = false, seekId = 0;
    let trackIds = "";
    const emit = (name: string) => el.dispatchEvent(new Event(name));
    const fail = (code: number) => {
      if (!live || error) return;
      error = code;
      emit("error");
    };
    let queue = Promise.resolve();
    const send = (action: string, args: object = {}) => {
      queue = queue.then(() => invoke<void>("api", { cmd: "android_media", args: { action, id, ...args } }))
        .catch(() => fail(3));
      return queue;
    };
    control.current = send;
    const updateVolume = () => { void send("volume", { value: muted ? 0 : volume }); emit("volumechange"); };
    const props: PropertyDescriptorMap = {
      play: { value: () => send("play") },
      pause: { value: () => void send("pause") },
      currentTime: { get: () => time, set: (value: number) => {
        time = buffer = value;
        ended = false;
        seeking = true;
        ready = 1;
        const next = ++seekId;
        emit("seeking");
        emit("waiting");
        void send("seek", { value: Math.round(value * 1000), seekId: next });
      } },
      paused: { get: () => paused },
      ended: { get: () => ended },
      seeking: { get: () => seeking },
      duration: { get: () => duration },
      readyState: { get: () => ready },
      buffered: { get: () => ({ length: buffer > time ? 1 : 0, start: () => time, end: () => buffer }) },
      volume: { get: () => volume, set: (v: number) => { volume = v; updateVolume(); } },
      muted: { get: () => muted, set: (v: boolean) => { muted = v; updateVolume(); } },
      playbackRate: { get: () => rate, set: (v: number) => { rate = v; void send("rate", { value: v }); emit("ratechange"); } },
      error: { get: () => error ? { code: error } : null },
    };
    for (const [key, prop] of Object.entries(props)) Object.defineProperty(el, key, { ...prop, configurable: true });
    const onState = (event: Event) => {
      const s = (event as CustomEvent<Snapshot>).detail;
      if (s.id !== id || !live) return;
      if (s.tracks) {
        const ids = s.tracks.filter(t => !t.audio).map(t => t.id).join(",");
        if (ids !== trackIds) {
          trackIds = ids;
          if (ids) void send("track", { value: selectedRef.current });
        }
        setAudio(s.tracks.filter(t => t.audio));
        onTracks(s.tracks.filter(t => !t.audio).map(t => ({ id: t.id, label: t.label, format: "vtt", embedded: true, lang: null, default: t.selected })));
        return;
      }
      if (s.error) return fail(s.error);
      // A queued snapshot from before the last seek must not finish it or roll back the clock.
      if (s.seekId !== seekId) return;
      const wasReady = ready;
      ready = s.state === 3 || s.state === 4 ? 4 : 1;
      time = s.time / 1000;
      buffer = s.buffer / 1000;
      if (seeking && ready === 4) { seeking = false; emit("seeked"); }
      if (s.duration > 0 && duration !== s.duration / 1000) {
        const first = !Number.isFinite(duration);
        duration = s.duration / 1000;
        emit("durationchange");
        if (first) emit("loadedmetadata");
        if (s.seekId !== seekId) return;
      }
      const justEnded = !ended && s.state === 4;
      ended = s.state === 4;
      const changed = (s.paused || ended) !== paused;
      paused = s.paused || ended;
      if (changed) emit(paused ? "pause" : "play");
      if (ready !== wasReady) emit(ready === 4 ? "canplay" : "waiting");
      if (!paused && ready === 4 && (changed || ready !== wasReady)) emit("playing");
      emit("timeupdate"); emit("progress");
      if (justEnded) emit("ended");
    };
    window.addEventListener("ani-media", onState);
    const dialog = el.closest<HTMLElement>("[data-layout]")!;
    const rect = () => {
      const r = el.getBoundingClientRect();
      const px = (n: number) => Math.round(n * window.devicePixelRatio);
      return { x: px(r.left), y: px(r.top), w: px(r.width), h: px(r.height), rotate: dialog.hasAttribute("data-rotated") };
    };
    document.documentElement.classList.add("native-playing");
    void send("open", { url, auto, subs: subtitles, ...rect() });
    if (rate !== 1) void send("rate", { value: rate });
    if (volume !== 1 || muted) updateVolume();
    const resize = () => void send("rect", rect());
    const obs = new ResizeObserver(resize);
    obs.observe(el);
    const rotation = new MutationObserver(resize);
    rotation.observe(dialog, { attributes: true, attributeFilter: ["data-rotated"] });
    window.addEventListener("resize", resize);
    return () => {
      live = false;
      obs.disconnect(); rotation.disconnect();
      window.removeEventListener("resize", resize);
      window.removeEventListener("ani-media", onState);
      document.documentElement.classList.remove("native-playing");
      control.current = () => {};
      void send("close");
      for (const key of Object.keys(props)) Reflect.deleteProperty(el, key);
    };
  }, [url, video]);
  useLayoutEffect(() => {
    selectedRef.current = selected;
    if (isAndroid && url) control.current("track", { value: selected });
  }, [url, selected]);
  return { audio, choose: (value: string) => control.current("track", { value, audio: true }) };
}
