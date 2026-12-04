import { useState } from "react";
import { ImageOff } from "lucide-react";
import { cn } from "@/lib/utils";

/**
 * 封面图：懒加载、淡入、加载失败时显示占位。
 * 比例与框差得多的图（如迷你动画、PV 常用的 16:9 截图）不裁切：完整显示在中间，背后垫一层同图的虚化铺满。
 */
export function Cover(props: { src: string | null; alt: string; className?: string }) {
  // 地址变化（补齐或更新）时重新加载，不沿用上一个地址的失败状态
  return <CoverImage key={props.src ?? ""} {...props} />;
}

function CoverImage({ src, alt, className }: { src: string | null; alt: string; className?: string }) {
  const [state, setState] = useState<"loading" | "loaded" | "error">(src ? "loading" : "error");
  const [fit, setFit] = useState<"cover" | "contain">("cover");
  const loaded = (el: HTMLImageElement) => {
    const box = el.parentElement;
    if (box && box.clientHeight > 0 && el.naturalHeight > 0) {
      // 裁掉超过约四分之一的宽度或高度时改为完整显示
      const ratio = el.naturalWidth / el.naturalHeight / (box.clientWidth / box.clientHeight);
      setFit(ratio > 1.35 || ratio < 0.74 ? "contain" : "cover");
    }
    setState("loaded");
  };
  return (
    <div className={cn("relative overflow-hidden bg-surface-3", className)}>
      {src && state === "loaded" && fit === "contain" && (
        <img src={src} alt="" aria-hidden draggable={false} referrerPolicy="no-referrer" className="absolute inset-0 size-full scale-110 object-cover opacity-70 blur-xl" />
      )}
      {src && state !== "error" && (
        <img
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
          onError={() => setState("error")}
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
