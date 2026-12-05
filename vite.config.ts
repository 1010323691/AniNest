import { fileURLToPath, URL } from "node:url";
import process from "node:process";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const host = process.env.TAURI_DEV_HOST;

// https://v2.tauri.app/start/frontend/vite/
export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  // 网页版字幕渲染（JASSUB 及其 wasm，约 4MB）只打进网页版：tauri build 时会设置 TAURI_ENV_PLATFORM，桌面版用 mpv 播放用不到
  define: { __WEB_SUBTITLES__: JSON.stringify(!process.env.TAURI_ENV_PLATFORM) },
  build: {
    // 桌面版 WebView 与网页版常见浏览器（含 Safari、Firefox）
    target: ["chrome120", "safari16", "firefox115"],
    minify: !process.env.TAURI_ENV_DEBUG,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
});
