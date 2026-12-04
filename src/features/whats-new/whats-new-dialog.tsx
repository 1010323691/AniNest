import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Dialog } from "radix-ui";
import { useTranslation } from "react-i18next";
import { Heart, Sparkles, Star } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Illustration } from "@/components/illustration";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import { compareVersions, entriesSince, type ChangelogEntry } from "./changelog";

/** 上次运行的版本号，用来判断是否刚升级 */
const LAST_VERSION_KEY = "aninest.lastVersion";
/** 旧版本就会写入的本地存储键：有它而没有上次版本号，说明是从记录版本号之前的版本升级上来的 */
const LEGACY_KEYS = ["aninest.boot", "aninest.ui"];
/** 记录版本号之前的最后一个版本（首个发布版） */
const LEGACY_VERSION = "0.1.0";
/** 本版本起首次启动就写入，区分「旧版升级」与「全新安装后首启没来得及记下版本号」 */
const SEEN_KEY = "aninest.whatsNewSeen";
/** 必须在界面渲染前取：启动后设置一加载就会写入旧键，届时全新安装也分不出来 */
const upgradedFromLegacy = (() => {
  try {
    const legacy =
      localStorage.getItem(LAST_VERSION_KEY) === null &&
      localStorage.getItem(SEEN_KEY) === null &&
      LEGACY_KEYS.some((k) => localStorage.getItem(k) !== null);
    localStorage.setItem(SEEN_KEY, "1");
    return legacy;
  } catch {
    return false;
  }
})();

/** 本次启动要展示的更新内容；当场记下当前版本，所以每次升级只弹一次。全新安装不弹。 */
function pendingEntries(current: string): ChangelogEntry[] {
  let previous: string | null;
  try {
    previous = localStorage.getItem(LAST_VERSION_KEY);
    localStorage.setItem(LAST_VERSION_KEY, current);
  } catch {
    return [];
  }
  if (previous === null) return upgradedFromLegacy ? entriesSince(LEGACY_VERSION, current) : [];
  if (compareVersions(current, previous) <= 0) return [];
  return entriesSince(previous, current);
}

const DOTS = ["bg-sakura", "bg-mint", "bg-sky", "bg-apricot"];

export function WhatsNewDialog() {
  const { t, i18n } = useTranslation();
  const appInfo = useQuery({ queryKey: queryKeys.appInfo, queryFn: ipc.getAppInfo, staleTime: Infinity });
  const version = appInfo.data?.version;
  const [entries, setEntries] = useState<ChangelogEntry[]>([]);
  const [open, setOpen] = useState(false);

  useEffect(() => {
    if (!version) return;
    const list = pendingEntries(version);
    if (list.length) {
      setEntries(list);
      setOpen(true);
    }
  }, [version]);

  const latest = entries[0]?.version;
  if (!latest) return null;
  const lang = i18n.language === "en-US" ? "en-US" : "zh-CN";

  const star = () => {
    ipc.openRepo().catch((e: AppError) => toast.error(t("common.errorTitle"), e.message));
  };

  return (
    <Dialog.Root open={open} onOpenChange={setOpen}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-50 animate-fade-in bg-black/50" />
        <Dialog.Content
          aria-describedby={undefined}
          // 不自动聚焦按钮，避免一打开就带着焦点框
          onOpenAutoFocus={(e) => e.preventDefault()}
          className="fixed top-1/2 left-1/2 z-50 flex max-h-[min(640px,88vh)] w-[min(460px,92vw)] -translate-x-1/2 -translate-y-1/2 animate-pop-in flex-col overflow-hidden rounded-2xl border border-border-strong bg-surface-2 shadow-pop"
        >
          {/* 顶部：柔和的樱粉到薄荷渐变，配吉祥物与版本号 */}
          <div className="relative flex shrink-0 flex-col items-center bg-[linear-gradient(160deg,var(--sakura-soft),var(--mint-soft)_70%,transparent)] px-6 pt-6 pb-4 text-center">
            <Sparkles aria-hidden className="absolute top-5 left-7 size-4 text-apricot" strokeWidth={1.75} />
            <Sparkles aria-hidden className="absolute top-12 right-8 size-3 text-sakura" strokeWidth={1.75} />
            <Illustration name="library" className="size-28" />
            <span className="mt-1 rounded-full bg-surface-2/80 px-2.5 py-0.5 text-[12px] font-medium text-accent tabular-nums">v{latest}</span>
            <Dialog.Title className="mt-2 text-lg font-semibold">{t("whatsNew.title")}</Dialog.Title>
            <p className="mt-1 text-[13px] text-fg-muted">{t("whatsNew.subtitle")}</p>
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto px-6 py-3">
            {entries.map((entry) => (
              <section key={entry.version} className="py-1">
                {entries.length > 1 && <h3 className="mb-1.5 text-[12px] font-medium text-fg-subtle tabular-nums">v{entry.version}</h3>}
                <ul className="space-y-2">
                  {(entry.notes[lang] ?? entry.notes["zh-CN"]).map((note, i) => (
                    <li key={i} className="flex gap-2.5 text-[13px] leading-relaxed">
                      <span aria-hidden className={`mt-[7px] size-1.5 shrink-0 rounded-full ${DOTS[i % DOTS.length]}`} />
                      <span>{note}</span>
                    </li>
                  ))}
                </ul>
              </section>
            ))}
          </div>

          {/* 求支持：抱爱心的小巢 + 去 GitHub 点 Star */}
          <div className="shrink-0 px-6 pt-1 pb-5">
            <div className="flex items-center gap-3 rounded-xl bg-sakura-soft px-3 py-3">
              <Illustration name="subscription" className="size-14" />
              <div className="min-w-0 flex-1">
                <p className="flex items-center gap-1 text-[13px] font-medium">
                  {t("whatsNew.supportTitle")}
                  <Heart aria-hidden className="size-3.5 fill-current text-sakura" />
                </p>
                <p className="mt-0.5 text-[12px] leading-relaxed text-fg-muted">{t("whatsNew.supportDesc")}</p>
              </div>
            </div>
            <div className="mt-4 flex justify-end gap-2">
              <Dialog.Close asChild>
                <Button variant="ghost">{t("whatsNew.close")}</Button>
              </Dialog.Close>
              <Button variant="primary" onClick={star}>
                <Star className="fill-current" />
                {t("whatsNew.star")}
              </Button>
            </div>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
