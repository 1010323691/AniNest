import { useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { createClock } from "./danmaku-clock";
import { fontSizeFor, layoutDanmaku, type DanmakuComment, type Placed } from "./danmaku-layout";
import type { DanmakuPrefs } from "./danmaku-prefs";
import { createStage, type Sprite } from "./danmaku-stage";

const FONT_FAMILY = `"PingFang SC", "Microsoft YaHei", "Noto Sans CJK SC", "Hiragino Sans GB", sans-serif`;
const fontOf = (size: number) => `600 ${size}px ${FONT_FAMILY}`;

interface Props {
  video: RefObject<HTMLVideoElement | null>;
  /** 换集 / 换源时视频元素会换掉，据此重新绑定 */
  mediaKey: unknown;
  comments: readonly DanmakuComment[];
  prefs: DanmakuPrefs;
}

/** 平台用户弹幕标识色（品牌粉） */
const PLATFORM_MARK = "#ff5c7f";

/** 文字左右的留白：描边和「自己发的」边框要画得下 */
const INSET = 4;

/** 把一条弹幕画成一张小画布，之后只移动、不再重画 */
function drawSprite(item: Placed, lineHeight: number, fontSize: number, opacity: number): Sprite {
  const dpr = window.devicePixelRatio || 1;
  const el = document.createElement("canvas");
  const width = Math.ceil(item.width) + INSET * 2;
  // 平台弹幕的下划线可能略低于行高
  const height = Math.ceil(lineHeight) + 4;
  el.width = Math.ceil(width * dpr);
  el.height = Math.ceil(height * dpr);
  el.style.cssText = `position:absolute;left:0;top:0;width:${el.width / dpr}px;height:${el.height / dpr}px;will-change:transform`;
  const ctx = el.getContext("2d");
  if (!ctx) return { el, inset: INSET };
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.font = fontOf(fontSize);
  ctx.textBaseline = "top";
  ctx.globalAlpha = opacity;
  ctx.lineJoin = "round";
  ctx.lineWidth = Math.max(2, fontSize / 9);
  ctx.strokeStyle = "rgba(0,0,0,0.75)";
  const c = item.comment;
  const y = (lineHeight - fontSize) / 2;
  ctx.strokeText(c.text, INSET, y);
  ctx.fillStyle = `#${(c.color & 0xffffff).toString(16).padStart(6, "0")}`;
  ctx.fillText(c.text, INSET, y);
  // AniNest 平台用户发的弹幕：文字下方一条品牌色细线作标识
  if (c.source === "aninest" && !c.own) {
    ctx.fillStyle = PLATFORM_MARK;
    ctx.fillRect(INSET, y + fontSize + 1, item.width, Math.max(2, fontSize / 12));
  }
  if (c.own) {
    ctx.lineWidth = 1.5;
    ctx.strokeStyle = "rgba(255,255,255,0.9)";
    ctx.strokeRect(INSET - 3, 1, item.width + 6, lineHeight - 2);
  }
  return { el, inset: INSET };
}

/**
 * 弹幕层：播放舞台里一层不接收点击的容器，全屏、旋转、小窗都随舞台变化。
 * 所有经网页播放页的端（桌面、网页、手机、Android 独立版）共用；mpv 接管时另由后端生成 ASS。
 */
export function DanmakuLayer({ video, mediaKey, comments, prefs }: Props) {
  const layer = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });

  // 舞台旋转用的是 CSS transform，ResizeObserver 给的是未旋转的尺寸，正好是弹幕层自己的坐标系
  useLayoutEffect(() => {
    const el = layer.current;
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
    const el = layer.current;
    const v = video.current;
    if (!el || !v || !layout) return;
    const clock = createClock(v);
    const stage = createStage({
      layer: el,
      layout,
      clock,
      rate: () => (Number.isFinite(v.playbackRate) && v.playbackRate > 0 ? v.playbackRate : 1),
      sprite: (item) => drawSprite(item, layout.lineHeight, fontSize, prefs.opacity),
    });
    // 时钟先注册，事件到这里时它已经更新过
    const sync = () => stage.sync();
    const reset = () => stage.sync(true);
    const events = ["play", "playing", "pause", "waiting", "canplay", "ended", "ratechange", "timeupdate"];
    events.forEach((e) => v.addEventListener(e, sync));
    const jumps = ["seeking", "seeked"];
    jumps.forEach((e) => v.addEventListener(e, reset));
    // 回到前台时按当前播放时间重排
    document.addEventListener("visibilitychange", reset);
    stage.sync(true);
    return () => {
      events.forEach((e) => v.removeEventListener(e, sync));
      jumps.forEach((e) => v.removeEventListener(e, reset));
      document.removeEventListener("visibilitychange", reset);
      stage.dispose();
      clock.dispose();
    };
  }, [video, mediaKey, layout, fontSize, prefs.opacity]);

  return <div ref={layer} aria-hidden data-danmaku-layer="" className="pointer-events-none absolute inset-0 size-full overflow-hidden [contain:strict]" />;
}
