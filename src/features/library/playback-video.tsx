import type { ComponentPropsWithRef } from "react";

/** Both media sources use the same surface and click/fullscreen behaviour. */
export function PlaybackVideo({ children, ...props }: ComponentPropsWithRef<"video">) {
  return (
    <video autoPlay playsInline className="size-full" {...props} onClick={event => {
      const video = event.currentTarget;
      if (video.paused || video.ended) void video.play().catch(() => {});
      else video.pause();
    }}>
      {children}
    </video>
  );
}
