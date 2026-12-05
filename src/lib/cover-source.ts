import { useMemo } from "react";
import { useSettings } from "@/hooks/useSettings";
import { useSourceStatus } from "@/hooks/useSourceStatus";
import { mirrorImageHost } from "@/types/settings";

/** 后端统一把封面存成官方图片地址，显示时按需换成备用源 */
const OFFICIAL = "https://lain.bgm.tv";
const STORE_KEY = "aninest.coverMirrorFirst";

/** 官方图片加载失败过就先走备用源（本次运行内记住，重启后重新试官方） */
let mirrorFirst = sessionStorage.getItem(STORE_KEY) === "1";

function remember(value: boolean) {
  if (mirrorFirst === value) return;
  mirrorFirst = value;
  sessionStorage.setItem(STORE_KEY, value ? "1" : "0");
}

/**
 * 按尝试顺序排好的封面地址；没有备用源或不是 Bangumi 图片时只有原地址。
 * `officialDown`：后端已知官方连不上，直接先走备用源，不让每张图都去等官方超时
 */
export function coverCandidates(src: string, mirror: string | null, officialDown = false): string[] {
  if (!mirror || !src.startsWith(`${OFFICIAL}/`)) return [src];
  const alt = mirror + src.slice(OFFICIAL.length);
  return mirrorFirst || officialDown ? [alt, src] : [src, alt];
}

const isOfficial = (url: string) => url.startsWith(`${OFFICIAL}/`);

/**
 * 第 `index` 个地址加载成功后更新偏好：同一张图官方失败、备用源成功，说明官方图片连不上，之后先走备用源；
 * 官方成功则回到官方优先。单张图在官方上本来就坏了（备用源同样失败）不会改变偏好。
 */
export function reportCoverLoaded(candidates: string[], index: number) {
  const url = candidates[index];
  if (!url) return;
  if (isOfficial(url)) remember(false);
  else if (index > 0 && isOfficial(candidates[0] ?? "")) remember(true);
}

/**
 * 候选地址与对应的组件 key；顺序只在图片地址、备用源或官方连通状态变化时重算：
 * 加载偏好变化不会让已显示的封面重新加载，而得知官方连不上时还在等官方的封面立即改走备用源
 */
export function useCoverCandidates(src: string | null): { candidates: string[]; key: string } {
  const { data } = useSettings();
  const mirror = data ? mirrorImageHost(data.network) : null;
  const down = useSourceStatus().data?.officialUnreachable === true && mirror !== null;
  const candidates = useMemo(() => (src ? coverCandidates(src, mirror, down) : []), [src, mirror, down]);
  return { candidates, key: `${src ?? ""}|${mirror ?? ""}|${down ? 1 : 0}` };
}
