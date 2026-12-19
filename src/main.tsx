import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@/i18n";
import "@/styles/globals.css";
import { App } from "@/app/App";
import { installInputGuard } from "@/lib/input-guard";
import { installDocumentPin } from "@/lib/pin-document";
import { ipc } from "@/services/ipc";
import { isTauri, setMediaBase, setRuntimeContext } from "@/services/runtime";

async function bootstrap() {
  installInputGuard();
  installDocumentPin();
  // 仅在浏览器中预览界面（非 Tauri 环境）时启用模拟 IPC，生产构建会移除该分支。
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    const { installMockIpc } = await import("@/dev/mock-ipc");
    installMockIpc();
  }
  if (isTauri) {
    const ctx = await ipc.getRuntimeContext().catch(() => null);
    if (ctx) setRuntimeContext(ctx);
    // 桌面版（本地模式 / 远程模式）播放页读取媒体均通过本机媒体服务或本机代理
    if (!ctx || ctx.mode !== "pending") {
      setMediaBase(await ipc.getMediaBase().catch(() => null));
    }
  }
  const root = document.getElementById("root");
  if (!root) throw new Error("#root not found");
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}

void bootstrap();
