import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { Illustration, type IllustrationName } from "@/components/illustration";

interface EmptyStateProps {
  /** 页面级空状态用插画；筛选结果为空等次要场景用图标，保持克制。 */
  illustration?: IllustrationName;
  icon?: LucideIcon;
  title: string;
  description?: string;
  action?: ReactNode;
}

export function EmptyState({ illustration, icon: Icon, title, description, action }: EmptyStateProps) {
  return (
    <div className="flex flex-1 animate-slide-up flex-col items-center justify-center px-6 py-16 text-center mobile:px-4 mobile:py-10">
      {illustration ? (
        <Illustration name={illustration} className="mb-3" />
      ) : (
        Icon && (
          <div className="mb-5 flex size-16 items-center justify-center rounded-2xl bg-accent-soft text-accent">
            <Icon className="size-7" strokeWidth={1.75} />
          </div>
        )
      )}
      <h2 className="text-[17px] font-semibold">{title}</h2>
      {description && <p className="mt-2 max-w-md text-[13px] leading-relaxed text-balance text-fg-muted mobile:text-sm">{description}</p>}
      {action && <div className="mt-6 mobile:flex mobile:w-full mobile:max-w-sm mobile:flex-wrap mobile:justify-center mobile:gap-2.5 mobile:[&_button]:h-11">{action}</div>}
    </div>
  );
}
