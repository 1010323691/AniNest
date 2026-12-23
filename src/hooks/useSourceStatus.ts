import { useEffect } from "react";
import { type Query, type QueryClient, useQuery, useQueryClient } from "@tanstack/react-query";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";

/** 来自 Bangumi 的数据：取完（成功或失败）后重新读数据源状态；切换代理或备用源后全部重取 */
// latest：详情与播放目录的后台更新（见 useLocalFirst）
const BANGUMI_ROOTS = new Set(["calendar", "season", "search", "anime", "latest"]);
const isBangumiQuery = (q: Query) => BANGUMI_ROOTS.has(String(q.queryKey[0]));

/**
 * 官方 Bangumi 连不上的状态（后端记录，只读本机，不发请求）。
 * 连不上期间每分钟再读一次：后端的「连不上」记录过一段时间会失效，界面要跟上
 */
export function useSourceStatus() {
  return useQuery({
    queryKey: queryKeys.sourceStatus,
    queryFn: ipc.getSourceStatus,
    staleTime: Infinity,
    refetchInterval: (q) => (q.state.data?.officialUnreachable ? 60_000 : false),
  });
}

/**
 * 盯住 Bangumi 数据的请求：每次取完都重新读数据源状态。
 * 有缓存可退回时后端不报错，靠状态得知连不上；弹窗与封面先走哪个图片源都据此决定
 */
export function useSourceWatcher() {
  const qc = useQueryClient();
  useEffect(
    () =>
      qc.getQueryCache().subscribe((event) => {
        if (event.type !== "updated" || !isBangumiQuery(event.query)) return;
        const { type } = event.action;
        if (type === "success" || type === "error") void qc.invalidateQueries({ queryKey: queryKeys.sourceStatus });
      }),
    [qc],
  );
}

/**
 * 再试一次（科学上网打开后就能恢复）：先试连官方更新连通状态——页面数据可能全在缓存里，
 * 单靠重取不会访问官方——再重取当前页面上的 Bangumi 数据
 */
export async function retryBangumiData(qc: QueryClient) {
  try {
    qc.setQueryData(queryKeys.sourceStatus, await ipc.probeSource());
  } catch {
    // 试连本身出错时状态不变，下面的重取照常进行
  }
  await qc.refetchQueries({ predicate: isBangumiQuery, type: "active" });
}

/**
 * 代理或备用源变了：中止还在等官方超时的请求，Bangumi 数据全部标记过期。
 * 回到发现页、时间表等页面时立即重取（后端已知官方连不上时直接走备用源）
 */
export async function refetchBangumiData(qc: QueryClient) {
  await qc.cancelQueries({ predicate: isBangumiQuery });
  await qc.invalidateQueries({ predicate: isBangumiQuery });
  await qc.invalidateQueries({ queryKey: queryKeys.sourceStatus });
}
