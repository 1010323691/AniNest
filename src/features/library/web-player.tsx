import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Check, Link2, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { Button } from "@/components/ui/button";
import { ipc } from "@/services/ipc";
import { mediaUrl } from "@/services/runtime";
import type { MediaFile } from "@/types/library";

const SAVE_EVERY = 5;

/** 网页版正在播放的剧集（桌面版用独立的 mpv 窗口） */
export const useWebPlayer = create<{ file: MediaFile | null }>(() => ({ file: null }));

function copyByCommand(text: string): boolean {
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.appendChild(area);
  area.select();
  let ok = false;
  try {
    ok = document.execCommand("copy");
  } catch {
    ok = false;
  }
  area.remove();
  if (!ok) window.prompt("", text);
  return ok;
}

/** 网页版播放器：浏览器直接播放媒体库文件，定期回报进度。编码浏览器不支持时可复制链接交给外部播放器 */
export function WebPlayer() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const file = useWebPlayer((s) => s.file);
  const video = useRef<HTMLVideoElement>(null);
  const lastSaved = useRef(0);
  const [failed, setFailed] = useState(false);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    setFailed(false);
    setCopied(false);
    lastSaved.current = 0;
  }, [file]);

  if (!file) return null;

  const save = (finished: boolean): Promise<void> => {
    const v = video.current;
    if (!v || !Number.isFinite(v.currentTime) || (v.currentTime < 1 && !finished)) return Promise.resolve();
    lastSaved.current = v.currentTime;
    return ipc.savePlayback(file.id, finished ? 0 : v.currentTime, Number.isFinite(v.duration) ? v.duration : null, finished);
  };
  const close = () => {
    // 等最后一次进度保存完再刷新：媒体库排序与「继续」的集数都取决于它
    const saved = save(false).catch(() => {});
    useWebPlayer.setState({ file: null });
    void saved.then(() => {
      void qc.invalidateQueries({ queryKey: ["library"] });
      void qc.invalidateQueries({ queryKey: ["library-files"] });
    });
  };
  const copy = () => {
    const url = mediaUrl(file.id);
    // 局域网 http 访问不是安全上下文，没有 navigator.clipboard：退回到选中文本再复制
    if (navigator.clipboard) {
      void navigator.clipboard.writeText(url).then(() => setCopied(true), () => setCopied(copyByCommand(url)));
    } else {
      setCopied(copyByCommand(url));
    }
  };

  return (
    <div role="dialog" aria-label={file.title} className="fixed inset-0 z-50 flex flex-col bg-black">
      <div className="flex h-12 shrink-0 items-center gap-3 px-4 text-white">
        <p className="min-w-0 flex-1 truncate text-sm">
          {file.title}
          {file.episode != null && <span className="ml-2 text-white/60">{t("anime.episodeN", { n: file.episode })}</span>}
        </p>
        <Button variant="ghost" size="sm" className="w-36 justify-center text-white hover:bg-white/10" onClick={copy}>
          {copied ? <Check /> : <Link2 />}
          {copied ? t("player.linkCopied") : t("player.copyLink")}
        </Button>
        <button aria-label={t("common.dismiss")} className="flex size-9 items-center justify-center rounded-md hover:bg-white/10" onClick={close}>
          <X className="size-5" />
        </button>
      </div>
      <div className="relative min-h-0 flex-1">
        <video
          ref={video}
          key={file.id}
          src={mediaUrl(file.id)}
          controls
          autoPlay
          className="size-full"
          onLoadedMetadata={(e) => {
            const start = file.position ?? 0;
            if (start > 5 && !file.finished) e.currentTarget.currentTime = start;
          }}
          onTimeUpdate={(e) => {
            if (Math.abs(e.currentTarget.currentTime - lastSaved.current) >= SAVE_EVERY) void save(false);
          }}
          onPause={() => void save(false)}
          onEnded={() => void save(true)}
          onError={() => setFailed(true)}
        />
        {failed && (
          <div role="alert" className="absolute inset-x-0 top-1/2 mx-auto w-[min(28rem,90vw)] -translate-y-1/2 rounded-xl bg-surface-2 p-5 text-center text-[13px]">
            <p>{t("player.webUnsupported")}</p>
            <Button className="mt-3" variant="primary" size="sm" onClick={copy}>
              <Link2 />
              {copied ? t("player.linkCopied") : t("player.copyLink")}
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}
