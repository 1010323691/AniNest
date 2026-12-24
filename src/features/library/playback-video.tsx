import { useCallback, useEffect, useRef, type ComponentPropsWithRef } from "react";
import { togglePlayback } from "../online/stream-sync";
import { isWeb } from "@/services/runtime";

// iOS WebKit 在精确 1× 与其他倍速间切换时会更换音频算法，导致音画停顿。
// 让常速也走保音调路径。百万分之一的差异每小时约 3.6 ms，见 ADR 0008。
const iosWeb = isWeb && typeof navigator !== "undefined" && /AppleWebKit/.test(navigator.userAgent)
  && (/iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1));
const normalPlaybackRate = iosWeb ? 1.000001 : 1;

export function setPlaybackRate(video: HTMLVideoElement | null, rate: number) {
  const target = rate === 1 ? normalPlaybackRate : rate;
  if (video && video.playbackRate !== target) video.playbackRate = target;
}

export function displayedRate(video: HTMLVideoElement) {
  return video.playbackRate === normalPlaybackRate ? 1 : video.playbackRate;
}

interface AudioTrackLike {
  enabled: boolean;
  language?: string;
  label?: string;
  kind?: string;
}

interface AudioTrackListLike {
  readonly length: number;
  readonly [index: number]: AudioTrackLike;
  addEventListener?: (type: "addtrack" | "change", listener: () => void) => void;
  removeEventListener?: (type: "addtrack" | "change", listener: () => void) => void;
}

type VideoWithAudioTracks = HTMLVideoElement & { audioTracks?: AudioTrackListLike };

function audioTrackScore(track: AudioTrackLike): number {
  const lang = (track.language ?? "").trim().toLowerCase();
  const label = (track.label ?? "").trim().toLowerCase();
  const kind = (track.kind ?? "").trim().toLowerCase();
  const isJapanese = lang === "ja" || lang === "jpn" || lang.startsWith("ja-") || lang.startsWith("ja_");
  const isCommentary = kind === "commentary" || /commentary|评论|コメンタリー/.test(label);
  return (isCommentary ? 0 : 4) + (isJapanese ? 2 : 0) + (kind === "main" ? 1 : 0);
}

/**
 * WebKit/Safari 会同时播放 MP4 里所有未分组（alternate_group=0）且标记启用的音轨
 * （如 AAC 2.0 + AAC 5.1 双音轨片源），叠在一起会产生明显回声。
 * 检测到多条音轨同时启用时，只保留一条（优先非评论轨、日语、主音轨，默认第一条）。
 */
export function ensureSingleAudioTrack(video: HTMLVideoElement | null) {
  const tracks = (video as VideoWithAudioTracks | null)?.audioTracks;
  if (!tracks || tracks.length <= 1) return;
  const enabled: AudioTrackLike[] = [];
  for (let i = 0; i < tracks.length; i++) {
    const track = tracks[i];
    if (track?.enabled) enabled.push(track);
  }
  if (enabled.length <= 1) return;
  let keep = enabled[0]!;
  let best = audioTrackScore(keep);
  for (let i = 1; i < enabled.length; i++) {
    const candidate = enabled[i]!;
    const s = audioTrackScore(candidate);
    if (s > best) {
      best = s;
      keep = candidate;
    }
  }
  for (const track of enabled) {
    if (track !== keep) track.enabled = false;
  }
}

/** Both media sources use the same surface and click/fullscreen behaviour. */
export function PlaybackVideo({ children, ref, onLoadedMetadata, onLoadedData, onPlay, ...props }: ComponentPropsWithRef<"video">) {
  const innerRef = useRef<HTMLVideoElement | null>(null);
  const setRef = useCallback((node: HTMLVideoElement | null) => {
    innerRef.current = node;
    if (node && iosWeb && node.defaultPlaybackRate !== normalPlaybackRate) {
      // 换源时浏览器会从 defaultPlaybackRate 恢复实际倍速。
      node.defaultPlaybackRate = normalPlaybackRate;
      if (node.playbackRate === 1) node.playbackRate = normalPlaybackRate;
    }
    if (typeof ref === "function") ref(node);
    else if (ref) ref.current = node;
  }, [ref]);

  useEffect(() => {
    const el = innerRef.current;
    const tracks = (el as VideoWithAudioTracks | null)?.audioTracks;
    if (!el || !tracks) return;
    const enforce = () => ensureSingleAudioTrack(el);
    enforce();
    tracks.addEventListener?.("addtrack", enforce);
    tracks.addEventListener?.("change", enforce);
    el.addEventListener("seeked", enforce);
    el.addEventListener("playing", enforce);
    return () => {
      tracks.removeEventListener?.("addtrack", enforce);
      tracks.removeEventListener?.("change", enforce);
      el.removeEventListener("seeked", enforce);
      el.removeEventListener("playing", enforce);
    };
  }, []);

  return (
    <video
      ref={setRef}
      autoPlay
      playsInline
      // 固定在舞台最底层。调亮度的 filter 会让视频自成层叠上下文，不写明层级就会盖住弹幕
      className="relative -z-1 size-full"
      {...props}
      onLoadedMetadata={(event) => {
        ensureSingleAudioTrack(event.currentTarget);
        onLoadedMetadata?.(event);
      }}
      onLoadedData={(event) => {
        ensureSingleAudioTrack(event.currentTarget);
        onLoadedData?.(event);
      }}
      onPlay={(event) => {
        ensureSingleAudioTrack(event.currentTarget);
        onPlay?.(event);
      }}
      onClick={(event) => togglePlayback(event.currentTarget)}
    >
      {children}
    </video>
  );
}
