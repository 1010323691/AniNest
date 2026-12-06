import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@/i18n";
import "@/styles/globals.css";
import { App } from "@/app/App";
import { installInputGuard } from "@/lib/input-guard";
import { ipc } from "@/services/ipc";
import { isTauri, setMediaBase } from "@/services/runtime";

async function bootstrap() {
  installInputGuard();
  // 仅在浏览器中预览界面（非 Tauri 环境）时启用模拟 IPC，生产构建会移除该分支。
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    const { installMockIpc } = await import("@/dev/mock-ipc");
    installMockIpc();
  }
  // 桌面版播放页读取媒体用本机媒体服务；取不到时播放页不可用，仍可用 mpv 播放
  if (isTauri) setMediaBase(await ipc.getMediaBase().catch(() => null));
  const root = document.getElementById("root");
  if (!root) throw new Error("#root not found");
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}

void bootstrap();
