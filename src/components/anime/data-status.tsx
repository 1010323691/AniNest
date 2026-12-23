import { useEffect, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { CircleCheck, CloudOff, LoaderCircle, RotateCw } from "lucide-react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { Freshness } from "@/hooks/useCacheFirst";
import { formatRelative } from "@/lib/format";
import { cn } from "@/lib/utils";
import { ipc } from "@/services/ipc";
import type { FetchIssue, FetchStatus } from "@/types/anime";

/** 等到这么久才显示已等秒数：平时一两秒就完成，不必闪一下 */
const SHOW_SECS_AFTER = 3;

/** 后端记录的访问情况：访问中每秒读一次，结束后留下原因。旧版服务端没有这个命令，读不到就只显示笼统的说明 */
function useFetchStatus(animeId: number, phase: Freshness) {
  return useQuery<FetchStatus | null>({
    queryKey: ["fetch-status", animeId, phase],
    queryFn: () => ipc.getAnimeFetchStatus(animeId),
    enabled: phase !== "fresh",
    refetchInterval: (q) => (!q.state.error && (phase === "refreshing" || q.state.data?.active) ? 1000 : false),
    gcTime: 0,
    retry: false,
  }).data;
}

function issueText(t: TFunction, issue: FetchIssue, part: FetchStatus["part"]): string {
  return t(`dataStatus.issue.${issue.kind}`, { part: t(`dataStatus.part.${part}`), status: issue.status ?? "" });
}

/** 失败在哪一环：没连上、连上了没返回、服务器报错…… */
function failureText(t: TFunction, status: FetchStatus | null | undefined): string {
  // 官方近期连不上时先问备用源，它说没有就不再问官方：不能写成「已连上 Bangumi」
  if (status && !status.official && status.mirror?.kind === "notFound") return t("dataStatus.mirrorNotFound", { part: t(`dataStatus.part.${status.part}`) });
  if (!status?.official) return t("dataStatus.failed");
  const main = issueText(t, status.official, status.part);
  return status.mirror ? `${main}${t("dataStatus.mirrorFailed")}` : main;
}

function progressText(t: TFunction, status: FetchStatus | null | undefined): string {
  if (status?.active !== "mirror") return t("dataStatus.accessing");
  return status.official ? `${issueText(t, status.official, status.part)}${t("dataStatus.tryingMirror")}` : t("dataStatus.accessingMirror");
}

function Elapsed() {
  const { t } = useTranslation();
  const [secs, setSecs] = useState(0);
  useEffect(() => {
    const started = Date.now();
    const timer = setInterval(() => setSecs(Math.floor((Date.now() - started) / 1000)), 1000);
    return () => clearInterval(timer);
  }, []);
  // 每秒都在变，不让读屏软件跟着念
  return secs >= SHOW_SECS_AFTER ? <span aria-hidden className="tabular-nums"> {t("dataStatus.waited", { secs })}</span> : null;
}

function Row({ icon, tone, action, children }: { icon: ReactNode; tone?: string; action?: ReactNode; children: ReactNode }) {
  return (
    <div className={cn("flex min-h-9 items-center gap-2 rounded-lg px-3 py-1.5 text-[13px] text-fg-muted [&>svg]:size-4 [&>svg]:shrink-0", tone)}>
      {icon}
      <p role="status" className="min-w-0 flex-1">
        {children}
      </p>
      {action}
    </div>
  );
}

/**
 * 番剧资料的状态：页面上显示的是最新资料、本地缓存还是基本信息，以及正在访问、访问失败在哪一环。
 * `shown` 为空表示第一次加载还没有结果；位置始终占着，状态变化不会让下面的内容跳动
 */
export function DataStatus({ animeId, freshness, shown, onRetry }: { animeId: number; freshness: Freshness; shown: { fetchedAt?: number } | null; onRetry?: () => void }) {
  const { t, i18n } = useTranslation();
  const status = useFetchStatus(animeId, freshness);
  const time = shown?.fetchedAt ? formatRelative(new Date(shown.fetchedAt * 1000).toISOString(), i18n.language) : null;
  if (freshness === "fresh") {
    // 旧版服务端不返回时间：没有可说的
    return time ? <Row icon={<CircleCheck />}>{t("dataStatus.fresh", { time })}</Row> : null;
  }
  // 还没有结果时可能只是在读本地资料：确认后端在联网，才能说本地没有、正在访问
  if (!shown && !status?.active) return <Row icon={<LoaderCircle className="animate-spin" />}>{t("dataStatus.reading")}</Row>;
  const source = !shown ? t("dataStatus.nothing") : time ? t("dataStatus.cached", { time }) : t("dataStatus.basic");
  // 详情与播放目录会各自请求同一项资料：一个已经失败、另一个还在访问时，仍算访问中
  if (freshness === "refreshing" || status?.active)
    return (
      <Row icon={<LoaderCircle className="animate-spin" />} tone="bg-surface-3/70">
        {source}
        {progressText(t, status)}
        <Elapsed />
      </Row>
    );
  return (
    <Row
      icon={<CloudOff />}
      tone="bg-warning/10 text-warning"
      action={
        onRetry && (
          <Button size="sm" variant="ghost" className="shrink-0 text-warning hover:bg-warning/15 hover:text-warning mobile:h-10" onClick={onRetry}>
            <RotateCw />
            {t("common.retry")}
          </Button>
        )
      }
    >
      {source}
      {failureText(t, status)}
    </Row>
  );
}

/** 本地没有资料、第一次加载也失败时，给错误页用的原因；读不到时用后端的错误文字 */
export function useFailureReason(animeId: number, failed: boolean, fallback?: string) {
  const { t } = useTranslation();
  const status = useFetchStatus(animeId, failed ? "failed" : "fresh");
  return status?.official || status?.mirror ? failureText(t, status) : fallback;
}
