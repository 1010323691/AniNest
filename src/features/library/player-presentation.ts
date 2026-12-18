/**
 * 播放页布局边界见 docs/dev/player-presentation.md。
 * 媒体库、在线、直放、HLS 共用此处。取流方式和服务器位置不决定显示宿主。
 * APK 的 Media3 在 WebView 下方，严禁只把 DOM 或 video 放大全屏。
 */
export type PlayerHost = "android-app" | "android-web" | "browser" | "desktop";

export function playerHost(androidApp: boolean, desktopShell: boolean, userAgent: string): PlayerHost {
  if (androidApp) return "android-app";
  if (desktopShell) return "desktop";
  return /Android/i.test(userAgent) ? "android-web" : "browser";
}

interface Presentation {
  host: PlayerHost;
  domEnabled: boolean;
  touch: boolean;
  mobile: boolean;
  wide: boolean;
  shortLandscape: boolean;
  portrait: boolean;
  open: boolean;
  webFull: boolean;
  isFull: boolean;
}

export function playerPresentation(p: Presentation) {
  const app = p.host === "android-app";
  const hasDomFullscreen = !app && p.domEnabled;
  const useWindowFullscreen = p.host === "desktop" && !hasDomFullscreen;
  const touchFullscreen = p.touch && hasDomFullscreen && p.isFull;
  const phoneLandscape = p.touch && (p.shortLandscape || (app && p.wide));
  const immersive = p.webFull || phoneLandscape || touchFullscreen || (useWindowFullscreen && p.isFull);
  // DOM 全屏只能旋转占位内的舞台。网页全屏旋转外层，两处不能同时旋转。
  const rotateStage = touchFullscreen && p.portrait;
  const forceLandscape = p.touch && p.webFull && p.portrait && !p.isFull;
  const measureWebFull = p.open && p.touch && !app && !p.isFull && immersive;
  return {
    hasDomFullscreen, useWindowFullscreen, touchFullscreen, immersive, rotateStage, forceLandscape,
    measureWebFull,
    nativeFullscreen: app && p.open && immersive,
    fitAndroidPixels: p.open && p.host === "android-web" && touchFullscreen,
    blackChrome: !app && p.open && (immersive || p.mobile),
  };
}

/** 仅 iOS/iPadOS 主屏幕网页把状态栏留在视口外。分屏、地址栏、Android PWA 均不补。 */
export function standaloneStatusBar(appleStandalone: boolean, screen: { width: number; height: number }, width: number, height: number) {
  if (!appleStandalone) return 0;
  const short = Math.min(screen.width, screen.height);
  const long = Math.max(screen.width, screen.height);
  const [screenWidth, screenHeight] = width > height ? [long, short] : [short, long];
  const gap = screenHeight - height;
  return Math.abs(screenWidth - width) <= 1 && gap > 0 && gap <= 80 ? gap : 0;
}

/** Android Chrome 的全屏视口可能多出 1–2 个物理像素。只修正这种误差，禁止固定平移。 */
export function androidPixelLimit(size: number, visible: number, dpr: number, scale: number | undefined) {
  const pixels = Math.floor(size * dpr / 2) * 2;
  const excess = Math.round(visible * dpr) - pixels;
  return scale === 1 && excess > 0 && excess <= 2 ? pixels / dpr + "px" : "";
}
