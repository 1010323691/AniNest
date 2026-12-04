import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import type { AppError } from "@/types/app";
import type { CalendarDay, Cached } from "@/types/anime";

/** 正在连载（在放送表里）的番剧 id。与时间表共用同一份缓存：有缓存时只读本机，没有缓存时才获取一次放送表 */
export function useAiringIds(): Set<number> {
  const { data } = useQuery<Cached<CalendarDay[]>, AppError>({
    queryKey: queryKeys.calendar,
    queryFn: () => ipc.getCalendar("cached"),
    staleTime: 10 * 60_000,
  });
  return useMemo(() => new Set(data?.data.flatMap((d) => d.items.map((a) => a.id)) ?? []), [data]);
}
