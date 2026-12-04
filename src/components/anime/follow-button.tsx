import { Check, Heart } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button, type ButtonProps } from "@/components/ui/button";
import { useSubscribe } from "@/hooks/useSubscriptions";
import type { AnimeSummary } from "@/types/anime";

/** 一键追番。已追时显示「已追番」（不在此处取消，避免误触）。 */
export function FollowButton({ anime, followed, size = "md", className }: { anime: AnimeSummary; followed: boolean; size?: ButtonProps["size"]; className?: string }) {
  const { t } = useTranslation();
  const subscribe = useSubscribe();
  if (followed) {
    return (
      <Button size={size} variant="secondary" className={className} disabled>
        <Check />
        {t("follow.following")}
      </Button>
    );
  }
  return (
    <Button
      size={size}
      variant="primary"
      className={className}
      loading={subscribe.isPending}
      onClick={(e) => {
        e.preventDefault();
        e.stopPropagation();
        subscribe.mutate(anime);
      }}
    >
      <Heart />
      {t("follow.follow")}
    </Button>
  );
}
