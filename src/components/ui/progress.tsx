import { cn } from "@/lib/utils";

export function Progress({ value, tone = "accent", className }: { value: number; tone?: "accent" | "success" | "muted" | "danger"; className?: string }) {
  const pct = Math.max(0, Math.min(1, value)) * 100;
  const color = { accent: "bg-accent", success: "bg-success", muted: "bg-fg-subtle", danger: "bg-danger" }[tone];
  return (
    <div role="progressbar" aria-valuenow={Math.round(pct)} aria-valuemin={0} aria-valuemax={100} className={cn("h-1.5 w-full overflow-hidden rounded-full bg-surface-3", className)}>
      <div className={cn("h-full rounded-full transition-[width] duration-500 ease-out", color)} style={{ width: `${pct}%` }} />
    </div>
  );
}
