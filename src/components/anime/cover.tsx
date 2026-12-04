import { useState } from "react";
import { ImageOff } from "lucide-react";
import { cn } from "@/lib/utils";
import { reportCoverLoaded, useCoverCandidates } from "@/lib/cover-source";

/**
 * 封面图：懒加载、淡入、加载失败时显示占位。
 * 比例与框差得多的图（如迷你动画、PV 常用的 16:9 截图）不裁切：完整显示在中间，背后垫一层同图的虚化铺满。
 * 设置了备用数据源时，一个地址加载失败会换下一个地址再试。
 */
export function Cover(props: { src: string | null; alt: string; className?: string }) {
  const { candidates, key } = useCoverCandidates(props.src);
  // 地址变化（补齐或更新、换了备用源）时重新加载，不沿用上一个地址的失败状态
  return <CoverImage key={key} candidates={candidates} alt={props.alt} className={props.className} />;
}

function CoverImage({ candidates, alt, className }: { candidates: string[]; alt: string; className?: string }) {
  const [index, setIndex] = useState(0);
  const src = candidates[index] ?? null;
  const [state, setState] = useState<"loading" | "loaded" | "error">(src ? "loading" : "error");
  const [fit, setFit] = useState<"cover" | "contain">("cover");
  const loaded = (el: HTMLImageElement) => {
    const box = el.parentElement;
    if (box && box.clientHeight > 0 && el.naturalHeight > 0) {
      // 裁掉超过约四分之一的宽度或高度时改为完整显示
      const ratio = el.naturalWidth / el.naturalHeight / (box.clientWidth / box.clientHeight);
      setFit(ratio > 1.35 || ratio < 0.74 ? "contain" : "cover");
    }
    reportCoverLoaded(candidates, index);
    setState("loaded");
  };
  const failed = () => {
    if (index + 1 < candidates.length) setIndex(index + 1);
    else setState("error");
  };
  return (
    <div className={cn("relative overflow-hidden bg-surface-3", className)}>
      {src && state === "loaded" && fit === "contain" && (
        <img src={src} alt="" aria-hidden draggable={false} referrerPolicy="no-referrer" className="absolute inset-0 size-full scale-110 object-cover opacity-70 blur-xl" />
      )}
      {src && state !== "error" && (
        <img
          key={src}
          src={src}
          alt={alt}
          loading="lazy"
          decoding="async"
          draggable={false}
          referrerPolicy="no-referrer"
          ref={(el) => {
            // 已在缓存中的图片可能在绑定 onLoad 之前就完成加载
            if (el?.complete && el.naturalWidth > 0 && state === "loading") loaded(el);
          }}
          onLoad={(e) => loaded(e.currentTarget)}
          onError={failed}
          className={cn(
            "relative size-full transition-opacity duration-300",
            fit === "contain" ? "object-contain" : "object-cover",
            state === "loaded" ? "opacity-100" : "opacity-0",
          )}
        />
      )}
      {state === "error" && (
        <div className="absolute inset-0 flex items-center justify-center text-fg-subtle">
          <ImageOff className="size-6" strokeWidth={1.5} />
        </div>
      )}
    </div>
  );
}

/** 详情页顶部的封面虚化背景：纯装饰，加载失败时同样换备用源，全部失败就不显示 */
export function CoverBackdrop({ src }: { src: string }) {
  const { candidates, key } = useCoverCandidates(src);
  return <Backdrop key={key} candidates={candidates} />;
}

function Backdrop({ candidates }: { candidates: string[] }) {
  const [index, setIndex] = useState(0);
  const url = candidates[index];
  if (!url) return null;
  return (
    <img
      key={url}
      src={url}
      alt=""
      className="size-full scale-110 object-cover opacity-25 blur-3xl dark:opacity-30"
      referrerPolicy="no-referrer"
      onLoad={() => reportCoverLoaded(candidates, index)}
      onError={() => setIndex(index + 1)}
    />
  );
}
