import { useEffectEvent, useLayoutEffect, type RefObject } from "react";
import { isAndroid } from "@/services/runtime";

// 缓冲暂停属于播放器。用户暂停、打开选源和隐藏桌面窗口都必须撤销待恢复的播放。
const recovering = new WeakMap<HTMLVideoElement, () => void>();

export function playbackPaused(v: HTMLVideoElement) {
  return v.paused && !recovering.has(v);
}

export function pausePlayback(v: HTMLVideoElement | null) {
  if (!v) return;
  const cancel = recovering.get(v);
  if (cancel) {
    cancel();
    // 已经暂停的元素不会再发 pause，通知控件和进度保存逻辑。
    v.dispatchEvent(new Event("pause"));
  } else v.pause();
}

export function togglePlayback(v: HTMLVideoElement) {
  if (playbackPaused(v) || v.ended) void v.play().catch(() => {});
  else pausePlayback(v);
}

function ahead(v: HTMLVideoElement) {
  const ranges = v.buffered;
  for (let i = 0; i < ranges.length; i++) {
    if (ranges.start(i) <= v.currentTime && ranges.end(i) >= v.currentTime) return ranges.end(i) - v.currentTime;
  }
  return 0;
}

/** 在线播放跳转时先冻结媒体时钟，等目标画面和缓冲都就绪再让音频一起走。 */
export function useStreamSync(video: RefObject<HTMLVideoElement | null>, src: string | null, waiting: (value: boolean) => void, onFailure: () => void) {
  const fail = useEffectEvent(onFailure);
  useLayoutEffect(() => {
    const v = video.current;
    if (!v || !src || isAndroid) return; // Media3 用原生渲染器判断首帧。
    let generation = 0;
    let retryTarget: number | undefined;
    let frame: number | undefined;
    let timer: number | undefined;
    const clear = () => {
      ++generation;
      if (frame !== undefined) v.cancelVideoFrameCallback(frame);
      frame = undefined;
      window.clearTimeout(timer);
      recovering.delete(v);
    };
    const cancel = () => {
      clear();
      waiting(false);
    };
    // 有的解码器在暂停时不提交画面。恢复后核对实际提交的帧，防止只有音频时钟在走。
    const verify = (target: number) => {
      if (!v.requestVideoFrameCallback || !v.videoWidth || document.hidden) return;
      const id = generation;
      const inspect: VideoFrameRequestCallback = (_, meta) => {
        if (id !== generation) return;
        if (meta.mediaTime > target && Math.abs(meta.mediaTime - v.currentTime) < 0.35) {
          frame = undefined;
          window.clearTimeout(timer);
          retryTarget = undefined;
        } else frame = v.requestVideoFrameCallback(inspect);
      };
      frame = v.requestVideoFrameCallback(inspect);
      timer = window.setTimeout(() => {
        if (id !== generation) return;
        clear();
        if (document.hidden || v.paused || v.seeking || v.ended || v.error || v.currentTime <= target + 0.2) return;
        // 只在同一位置重新对齐一次，仍然无画面就停下并允许重试、换源。
        if (retryTarget !== undefined && Math.abs(retryTarget - target) < 0.1) {
          v.pause();
          fail();
        }
        retryTarget = target;
        v.currentTime = target;
      }, 1000);
    };
    const hold = (seek: boolean) => {
      if (v.error || playbackPaused(v)) return;
      // 片尾不再有后续帧，暂停会阻止浏览器发出 ended。若上次跳转仍在等帧，
      // 从最后一帧前恢复，避免在精确终点调用 play() 导致从头重播。
      if (v.currentTime >= v.duration - 0.05) {
        if (recovering.has(v)) {
          cancel();
          if (v.currentTime >= v.duration) v.currentTime = Math.max(0, v.duration - 0.04);
          void v.play().catch(() => {});
        }
        return;
      }
      if (v.ended) return;
      clear();
      const id = generation;
      const target = v.currentTime;
      recovering.set(v, cancel);
      waiting(true);
      v.pause();
      let rendered = !seek || !v.requestVideoFrameCallback || !v.videoWidth;
      let readyAt = 0;
      const check = () => {
        if (id !== generation) return;
        window.clearTimeout(timer);
        if (v.error || v.ended || !v.isConnected) return cancel();
        if (v.seeking || v.readyState < HTMLMediaElement.HAVE_FUTURE_DATA) {
          readyAt = 0;
        } else {
          const now = performance.now();
          readyAt ||= now;
          const elapsed = now - readyAt;
          // 部分浏览器暂停时不提交新帧，或只预读极少数据，不能无限等待。
          const buffered = ahead(v) >= Math.min(0.75 * v.playbackRate, v.duration - v.currentTime - 0.05);
          if ((rendered || elapsed >= 500) && (buffered || elapsed >= 1200)) {
            clear();
            const resumeId = generation;
            void v.play().then(() => {
              if (resumeId === generation && !v.paused && !v.seeking) verify(target);
            }).catch(() => {
              if (resumeId === generation && v.paused) {
                waiting(false);
                v.dispatchEvent(new Event("pause"));
              }
            });
            return;
          }
        }
        timer = window.setTimeout(check, 80);
      };
      if (!rendered) {
        const inspect: VideoFrameRequestCallback = (_, meta) => {
          if (id !== generation) return;
          if (Math.abs(meta.mediaTime - target) > 0.35) {
            frame = v.requestVideoFrameCallback(inspect);
            return;
          }
          frame = undefined;
          rendered = true;
          check();
        };
        frame = v.requestVideoFrameCallback(inspect);
      }
      check();
    };
    const seek = () => {
      if (playbackPaused(v)) clear();
      else hold(true);
    };
    const stall = () => {
      if (!v.seeking && !recovering.has(v) && v.readyState < 3 && v.played.length) hold(false);
    };
    const play = () => {
      if (v.paused) return;
      if (v.seeking) seek();
      else if (recovering.has(v)) clear();
    };
    v.addEventListener("seeking", seek);
    v.addEventListener("waiting", stall);
    v.addEventListener("play", play);
    v.addEventListener("error", clear);
    v.addEventListener("ended", clear);
    return () => {
      clear();
      v.removeEventListener("seeking", seek);
      v.removeEventListener("waiting", stall);
      v.removeEventListener("play", play);
      v.removeEventListener("error", clear);
      v.removeEventListener("ended", clear);
    };
  }, [video, src, waiting]);
}
