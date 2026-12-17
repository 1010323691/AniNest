import { useCallback, useEffect, useRef, type ComponentPropsWithRef } from "react";

interface AudioTrackLike {
  enabled: boolean;
}

interface AudioTrackListLike {
  readonly length: number;
  readonly [index: number]: AudioTrackLike;
  addEventListener?: (type: "addtrack", listener: () => void) => void;
  removeEventListener?: (type: "addtrack", listener: () => void) => void;
}

type VideoWithAudioTracks = HTMLVideoElement & { audioTracks?: AudioTrackListLike };

/**
 * WebKit/Safari 会同时播放 MP4 里所有未分组（alternate_group=0）且标记启用的音轨
 * （如 AAC 2.0 + AAC 5.1 双音轨片源），叠在一起会产生明显回声。
 * 检测到多条音轨同时启用时，只保留第一条。
 */
export function ensureSingleAudioTrack(video: HTMLVideoElement | null) {
  const tracks = (video as VideoWithAudioTracks | null)?.audioTracks;
  if (!tracks || tracks.length <= 1) return;
  let kept = false;
  for (let i = 0; i < tracks.length; i++) {
    const track = tracks[i];
    if (!track?.enabled) continue;
    if (!kept) kept = true;
    else track.enabled = false;
  }
}

/** Both media sources use the same surface and click/fullscreen behaviour. */
export function PlaybackVideo({ children, ref, onLoadedMetadata, onLoadedData, onPlay, ...props }: ComponentPropsWithRef<"video">) {
  const innerRef = useRef<HTMLVideoElement | null>(null);
  const setRef = useCallback((node: HTMLVideoElement | null) => {
    innerRef.current = node;
    if (typeof ref === "function") ref(node);
    else if (ref) ref.current = node;
  }, [ref]);

  useEffect(() => {
    const el = innerRef.current;
    const tracks = (el as VideoWithAudioTracks | null)?.audioTracks;
    if (!el || !tracks?.addEventListener) return;
    const enforce = () => ensureSingleAudioTrack(el);
    enforce();
    tracks.addEventListener("addtrack", enforce);
    return () => tracks.removeEventListener?.("addtrack", enforce);
  }, []);

  return (
    <video
      ref={setRef}
      autoPlay
      playsInline
      className="size-full"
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
      onClick={(event) => {
        const video = event.currentTarget;
        if (video.paused || video.ended) void video.play().catch(() => {});
        else video.pause();
      }}
    >
      {children}
    </video>
  );
}
