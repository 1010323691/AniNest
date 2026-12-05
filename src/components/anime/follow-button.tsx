import { useState } from "react";
import { Check, Heart } from "lucide-react";
import { useTranslation } from "react-i18next";
import { PickGroupDialog } from "@/components/anime/pick-group-dialog";
import { Button, type ButtonProps } from "@/components/ui/button";
import { useSettings } from "@/hooks/useSettings";
import { useSubscribe } from "@/hooks/useSubscriptions";
import type { AnimeSummary } from "@/types/anime";

/** 一键追番；设置为「指定字幕组」时先弹窗选字幕组与版本。已追时显示「已追番」（不在此处取消，避免误触）。 */
export function FollowButton({ anime, followed, size = "md", variant = "primary", className }: { anime: AnimeSummary; followed: boolean; size?: ButtonProps["size"]; variant?: "primary" | "secondary" | "outline"; className?: string }) {
  const { t } = useTranslation();
  const subscribe = useSubscribe();
  const settings = useSettings();
  const [picking, setPicking] = useState(false);
  const pinned = settings.data?.subscription.selectionMode === "pinnedGroup";
  if (followed) {
    return (
      <Button size={size} variant="secondary" className={className} disabled>
        <Check />
        {t("follow.following")}
      </Button>
    );
  }
  return (
    <>
      <Button
        size={size}
        variant={variant}
        className={className}
        loading={subscribe.isPending}
        onClick={(e) => {
          e.preventDefault();
          e.stopPropagation();
          if (pinned) setPicking(true);
          else subscribe.mutate(anime);
        }}
      >
        <Heart />
        {t("follow.follow")}
      </Button>
      {picking && <PickGroupDialog anime={anime} open={picking} onOpenChange={setPicking} />}
    </>
  );
}
