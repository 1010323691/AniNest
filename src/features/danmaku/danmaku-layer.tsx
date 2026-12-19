import { useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { createClock } from "./danmaku-clock";
import { fontSizeFor, frameAt, layoutDanmaku, type DanmakuComment } from "./danmaku-layout";
import type { DanmakuPrefs } from "./danmaku-prefs";

const FONT_FAMILY = `"PingFang SC", "Microsoft YaHei", "Noto Sans CJK SC", "Hiragino Sans GB", sans-serif`;
const fontOf = (size: number) => `600 ${size}px ${FONT_FAMILY}`;

interface Props {
  video: RefObject<HTMLVideoElement | null>;
  /** 换集 / 换源时视频元素会换掉，据此重新绑定 */
  mediaKey: unknown;
  comments: readonly DanmakuComment[];
  prefs: DanmakuPrefs;
}

/**
 * 弹幕层：播放舞台里一层不接收点击的 canvas，全屏、旋转、小窗都随舞台变化。
 * 所有经网页播放页的端（桌面、网页、手机、Android 独立版）共用；mpv 接管时另由后端生成 ASS。
 */
/** 平台用户弹幕标识色（品牌粉） */
const PLATFORM_MARK = "#ff5c7f";

export function DanmakuLayer({ video, mediaKey, comments, prefs }: Props) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });

  // 舞台旋转用的是 CSS transform，ResizeObserver 给的是未旋转的尺寸，正好是画布自己的坐标系
  useLayoutEffect(() => {
    const el = canvas.current;
    if (!el) return;
    // 先同步量一次：页面在后台时 ResizeObserver 要等到下次渲染才回调
    setSize({ width: el.clientWidth, height: el.clientHeight });
    const obs = new ResizeObserver(([entry]) => {
      const r = entry!.contentRect;
      setSize((s) => (s.width === r.width && s.height === r.height ? s : { width: r.width, height: r.height }));
    });
    obs.observe(el);
    return () => obs.disconnect();
  }, []);

  const fontSize = fontSizeFor(size.height, prefs.size);
  const layout = useMemo(() => {
    if (!size.width || !size.height || !comments.length) return null;
    const ctx = document.createElement("canvas").getContext("2d");
    if (!ctx) return null;
    ctx.font = fontOf(fontSize);
    const widths = new Map<string, number>();
    const measure = (text: string) => {
      let w = widths.get(text);
      if (w == null) widths.set(text, (w = ctx.measureText(text).width));
      return w;
    };
    return layoutDanmaku(comments, { width: size.width, height: size.height, fontSize, area: prefs.area, measure });
  }, [comments, size.width, size.height, fontSize, prefs.area]);

  useEffect(() => {
    const el = canvas.current;
    const v = video.current;
    const ctx = el?.getContext("2d");
    if (!el || !v || !ctx) return;
    const dpr = window.devicePixelRatio || 1;
    el.width = Math.round(size.width * dpr);
    el.height = Math.round(size.height * dpr);
    const clock = createClock(v);
    let raf = 0;
    let drawn = NaN;
    const draw = (t: number) => {
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, size.width, size.height);
      drawn = t;
      if (!layout) return;
      ctx.font = fontOf(fontSize);
      ctx.textBaseline = "top";
      ctx.globalAlpha = prefs.opacity;
      ctx.lineJoin = "round";
      ctx.lineWidth = Math.max(2, fontSize / 9);
      ctx.strokeStyle = "rgba(0,0,0,0.75)";
      const pad = (layout.lineHeight - fontSize) / 2;
      for (const { item, x } of frameAt(layout, t)) {
        const y = item.y + pad;
        const c = item.comment;
        ctx.strokeText(c.text, x, y);
        ctx.fillStyle = `#${(c.color & 0xffffff).toString(16).padStart(6, "0")}`;
        ctx.fillText(c.text, x, y);
        // AniNest 平台用户发的弹幕：文字下方一条品牌色细线作标识
        if (c.source === "aninest" && !c.own) {
          ctx.fillStyle = PLATFORM_MARK;
          ctx.fillRect(x, y + fontSize + 1, item.width, Math.max(2, fontSize / 12));
        }
        if (c.own) {
          ctx.save();
          ctx.lineWidth = 1.5;
          ctx.strokeStyle = "rgba(255,255,255,0.9)";
          ctx.strokeRect(x - 3, item.y + 1, item.width + 6, layout.lineHeight - 2);
          ctx.restore();
        }
      }
    };
    // 时间在走才逐帧重画；停住时画一帧后挂起，等播放、拖动等事件再继续
    const tick = () => {
      raf = 0;
      const t = clock.now();
      if (t !== drawn) draw(t);
      if (clock.running() && !document.hidden) raf = requestAnimationFrame(tick);
    };
    const wake = () => {
      if (!raf) raf = requestAnimationFrame(tick);
    };
    const events = ["play", "playing", "seeked", "seeking", "timeupdate", "ratechange", "pause"];
    events.forEach((e) => v.addEventListener(e, wake));
    document.addEventListener("visibilitychange", wake);
    draw(clock.now());
    wake();
    return () => {
      cancelAnimationFrame(raf);
      events.forEach((e) => v.removeEventListener(e, wake));
      document.removeEventListener("visibilitychange", wake);
      clock.dispose();
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.clearRect(0, 0, el.width, el.height);
    };
  }, [video, mediaKey, layout, size.width, size.height, fontSize, prefs.opacity]);

  return <canvas ref={canvas} aria-hidden data-danmaku-layer="" className="pointer-events-none absolute inset-0 size-full" />;
}
