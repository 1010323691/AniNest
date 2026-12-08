import { Check, Heart } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useFollowAction } from "@/components/anime/follow-action";
import { Button, type ButtonProps } from "@/components/ui/button";
import type { AnimeSummary } from "@/types/anime";

/** 一键追番；集数多的先选下载范围，设置为「指定字幕组」时再弹窗选字幕组与版本。已追时显示「已追番」（不在此处取消，避免误触）。 */
export function FollowButton({ anime, followed, size = "md", variant = "primary", className }: { anime: AnimeSummary; followed: boolean; size?: ButtonProps["size"]; variant?: "primary" | "secondary" | "outline"; className?: string }) {
  const { t } = useTranslation();
  const follow = useFollowAction(anime);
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
        loading={follow.pending}
        onClick={(e) => {
          e.preventDefault();
          e.stopPropagation();
          follow.run();
        }}
      >
        <Heart />
        {t("follow.follow")}
      </Button>
      {follow.dialog}
    </>
  );
}
