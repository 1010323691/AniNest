// 从生产模块加载，避免把分支逻辑复制进测试。Vite 也支持项目使用的 Node 20。
import { test } from "node:test";
import assert from "node:assert/strict";
import { runnerImport } from "vite";

const { playerHost, playerPresentation, standaloneStatusBar, androidPixelLimit } =
  (await runnerImport("./src/features/library/player-presentation.ts")).module;

const view = (changes = {}) => playerPresentation({
  host: "browser", domEnabled: true, touch: true, mobile: true, wide: false,
  shortLandscape: false, portrait: true, open: true, webFull: false, isFull: false,
  ...changes,
});

test("宿主优先于 UA，APK 与安卓网页不可互换", () => {
  assert.equal(playerHost(true, false, "Android Chrome"), "android-app");
  assert.equal(playerHost(false, false, "Android Chrome"), "android-web");
  assert.equal(playerHost(false, true, "Android"), "desktop");
  assert.equal(playerHost(false, false, "Macintosh"), "browser");
  const app = view({ host: "android-app", webFull: true });
  assert.ok(app.nativeFullscreen && app.forceLandscape);
  assert.ok(!app.hasDomFullscreen && !app.blackChrome && !app.measureWebFull && !app.fitAndroidPixels);
  assert.equal(view({ host: "android-app", wide: true }).nativeFullscreen, true);
  assert.equal(view({ host: "android-web", wide: true }).nativeFullscreen, false);
});

test("安卓浏览器只有触屏 DOM 全屏修正像素，拒绝后网页全屏只旋转外层", () => {
  const dom = view({ host: "android-web", isFull: true });
  assert.ok(dom.fitAndroidPixels && dom.rotateStage && dom.blackChrome && !dom.measureWebFull);
  const fallback = view({ host: "android-web", webFull: true });
  assert.ok(fallback.forceLandscape && !fallback.rotateStage && !fallback.fitAndroidPixels);
  assert.equal(view({ isFull: true }).fitAndroidPixels, false);
  assert.equal(view({ host: "android-web", isFull: true, touch: false }).fitAndroidPixels, false);
  assert.equal(androidPixelLimit(815, 2242 / 2.75, 2.75, 1), 2240 / 2.75 + "px");
  assert.equal(androidPixelLimit(412, 1082 / 2.625, 2.625, 1), 1080 / 2.625 + "px");
  for (const args of [[1280, 1280, 2, 1], [815, 600, 2.75, 1], [815, 815, 2.75, 2]]) {
    assert.equal(androidPixelLimit(...args), "");
  }
});

test("手机播放即黑，平板页内跟随主题，选源前和关闭后不占用状态栏", () => {
  assert.equal(view().blackChrome, true);
  assert.equal(view({ mobile: false }).blackChrome, false);
  assert.equal(view({ mobile: false, isFull: true }).blackChrome, true);
  assert.equal(view({ mobile: false, webFull: true }).blackChrome, true);
  assert.equal(view({ open: false, webFull: true }).blackChrome, false);
  assert.equal(view({ shortLandscape: true, portrait: false }).immersive, true);
});

test("主屏幕状态栏按物理方向补偿，普通网页、分屏和异常高度不补", () => {
  const screen = { width: 834, height: 1209 };
  assert.equal(standaloneStatusBar(true, screen, 1209, 802), 32);
  assert.equal(standaloneStatusBar(true, screen, 834, 1177), 32);
  assert.equal(standaloneStatusBar(false, screen, 834, 1177), 0);
  assert.equal(standaloneStatusBar(true, screen, 744, 1177), 0);
  assert.equal(standaloneStatusBar(true, screen, 834, 1100), 0);
});

test("桌面壳按能力回退窗口全屏，浏览器无权调用 Tauri", () => {
  const desktop = { host: "desktop", touch: false, mobile: false, wide: true, isFull: true };
  assert.ok(view(desktop).hasDomFullscreen && !view(desktop).useWindowFullscreen);
  const windowed = view({ ...desktop, domEnabled: false });
  assert.ok(windowed.useWindowFullscreen && windowed.immersive && !windowed.measureWebFull);
  assert.equal(view({ domEnabled: false }).useWindowFullscreen, false);
});

test("方向切换、全屏回调交叠、关闭时各端互斥", () => {
  for (const host of ["browser", "android-web", "android-app", "desktop"]) {
    for (let flags = 0; flags < 64; flags++) {
      const [open, touch, portrait, webFull, isFull, domEnabled] = [1, 2, 4, 8, 16, 32].map(bit => !!(flags & bit));
      const p = view({ host, open, touch, portrait, webFull, isFull, domEnabled });
      assert.ok(!(p.rotateStage && p.forceLandscape), host);
      assert.ok([p.nativeFullscreen, p.fitAndroidPixels, p.measureWebFull].filter(Boolean).length <= 1, host);
      if (!open) assert.ok(!p.nativeFullscreen && !p.fitAndroidPixels && !p.measureWebFull && !p.blackChrome, host);
    }
  }
});

test("主屏幕入口保留安全区声明，浅色启动时不预设全屏黑底", async () => {
  const { readFile } = await import("node:fs/promises");
  const html = await readFile("index.html", "utf8");
  const manifest = JSON.parse(await readFile("public/manifest.webmanifest", "utf8"));
  const meta = name => html.match(/<meta\b[^>]*>/gi)
    .find(tag => tag.includes(`name="${name}"`))?.match(/content="([^"]*)"/)?.[1];
  assert.match(meta("viewport"), /viewport-fit=cover/);
  assert.equal(meta("apple-mobile-web-app-capable"), "yes");
  assert.equal(meta("apple-mobile-web-app-status-bar-style"), "default");
  assert.ok(meta("theme-color"));
  assert.match(html, /<div data-status-tint aria-hidden="true"><\/div>/);
  assert.equal(manifest.display, "standalone");
  assert.equal(manifest.orientation, "any");
});

test("iOS 状态栏取色条满足 WebKit 取样条件，且不影响其他宿主", async () => {
  const { readFile } = await import("node:fs/promises");
  const css = (await readFile("src/styles/globals.css", "utf8")).replace(/\/\*[\s\S]*?\*\//g, "");
  // 默认隐藏，只在 iOS 主屏幕里打开
  assert.match(css, /^\[data-status-tint\] \{\s*display: none;\s*\}/m);
  const rule = css.match(/@media \(display-mode: standalone\) \{\s*@supports \(-webkit-touch-callout: none\) \{\s*\[data-status-tint\] \{([\s\S]*?)\}/)?.[1];
  assert.ok(rule, "scoped to iOS standalone");
  assert.match(rule, /position: fixed;/);
  assert.match(rule, /display: block;/);
  // 不超过 10px 时 WebKit 改为采样像素，而取色条不绘制内容
  assert.ok(Number(rule.match(/height: (\d+)px;/)?.[1]) > 10);
  assert.match(rule, /background-clip: text;/);
  assert.match(rule, /background-color: var\(--surface\);/);
  // iPad 点按后锁定颜色，固定用黑色；界线要落在最宽的 iPhone（440）和最窄的 iPad（744）之间
  const ipad = css.match(/@media \(min-device-width: (\d+)px\) \{\s*\[data-status-tint\] \{\s*background-color: #000 !important;/)?.[1];
  assert.ok(Number(ipad) > 440 && Number(ipad) < 744, "iPad keeps a black status bar");
  // 取色条与 syncBrowserChrome 的 theme-color 同色
  const surfaces = [...css.matchAll(/--surface: (#\w+);/g)].map(m => m[1]);
  const chrome = await readFile("src/hooks/useApplyPreferences.ts", "utf8");
  assert.equal(surfaces.length, 2);
  for (const color of surfaces) assert.ok(chrome.includes(`"${color}"`), color);
});
