import appIcon from "@/assets/app-icon.png";

/** 应用图标（与安装包图标同源），用于侧栏品牌位。 */
export function LogoMark({ className }: { className?: string }) {
  return <img src={appIcon} alt="" aria-hidden draggable={false} className={className} />;
}
