import { cn } from "@/lib/utils";

const files = import.meta.glob<string>("@/assets/illustrations/*.webp", { eager: true, import: "default" });
const src = (name: string) => files[`/src/assets/illustrations/${name}.webp`];

export type IllustrationName = "search" | "schedule" | "subscription" | "download" | "library" | "error" | "goodbye";

/** 吉祥物「番栖」插画：装饰性图片，信息由旁边的标题承担。尺寸固定，深色主题下自动降低亮度。 */
export function Illustration({ name, className }: { name: IllustrationName; className?: string }) {
  return (
    <div aria-hidden className={cn("relative size-40 shrink-0", className)}>
      <div className="absolute inset-[8%] rounded-full bg-[radial-gradient(closest-side,var(--accent-soft),transparent)]" />
      <img src={src(name)} alt="" draggable={false} decoding="async" className="illust relative size-full object-contain" />
    </div>
  );
}
