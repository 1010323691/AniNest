import { useEffect } from "react";
import { useIsOnlineMode } from "@/hooks/useWatchMode";
import { type QueryClient, type QueryKey, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { ipc } from "@/services/ipc";
import { isWeb, SERVER_RECONNECTED_EVENT } from "@/services/runtime";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import { displayName, type AnimeDetail, type AnimeSummary, type DowngradeOffer, type EpisodeRange, type Subscription, type SubscriptionPatch } from "@/types/anime";
import { create } from "zustand";
import { useTauriEvent } from "./useTauriEvent";

/** 本次打开应用后点追番、还没看过降级提示的订阅：首次搜索完成后在任何页面提示；关掉一次后只在进入详情页时再提示 */
export const useFollowWatch = create<{ ids: number[]; add: (id: number) => void; remove: (id: number) => void }>((set) => ({
  ids: [],
  add: (id) => set((s) => (s.ids.includes(id) ? s : { ids: [...s.ids, id] })),
  remove: (id) => set((s) => ({ ids: s.ids.filter((x) => x !== id) })),
}));

export function useSubscriptions() {
  return useQuery<Subscription[], AppError>({ queryKey: queryKeys.subscriptions, queryFn: ipc.listSubscriptions, staleTime: 10_000 });
}

/** 已追番剧 ID 集合，用于在卡片上显示「已追」。 */
export function useFollowedIds(): Set<number> {
  const { data } = useSubscriptions();
  return new Set(data?.map((s) => s.animeId) ?? []);
}

/**
 * 失效并重新读取。先取消在途请求：首次加载还没返回时收到变更事件，
 * TanStack Query 会复用那次（变更前发出的）请求，结果是旧的。
 */
export function refetchFresh(qc: QueryClient, queryKey: QueryKey) {
  void qc.cancelQueries({ queryKey }).then(() => qc.invalidateQueries({ queryKey }));
}

/** 后端刷新订阅后自动更新相关数据。挂在应用根部一次即可。 */
export function useSubscriptionEvents() {
  const qc = useQueryClient();
  useEffect(() => {
    if (!isWeb) return;
    const refresh = () => {
      for (const key of [
        queryKeys.subscriptions, queryKeys.library, queryKeys.downloads, queryKeys.settings, queryKeys.sourceStatus,
        ["anime"], ["library-files"], ["releases"], ["release-groups"], ["draft-status"], ["downgrade-offer"],
      ]) refetchFresh(qc, key);
    };
    window.addEventListener(SERVER_RECONNECTED_EVENT, refresh);
    return () => window.removeEventListener(SERVER_RECONNECTED_EVENT, refresh);
  }, [qc]);
  useTauriEvent("subscriptions-changed", () => {
    refetchFresh(qc, queryKeys.subscriptions);
    refetchFresh(qc, ["anime"]);
    refetchFresh(qc, ["releases"]);
    refetchFresh(qc, ["release-groups"]);
    refetchFresh(qc, ["draft-status"]);
    refetchFresh(qc, queryKeys.heldDownloads);
    // 集数偏移变化时已入库文件会改名
    refetchFresh(qc, queryKeys.library);
    refetchFresh(qc, ["library-files"]);
  });
  // 下载进行中每两秒一次：不取消在途请求，否则慢的读取会被反复打断
  useTauriEvent("downloads-changed", () => void qc.invalidateQueries({ queryKey: queryKeys.downloads }));
  useTauriEvent("library-changed", () => {
    refetchFresh(qc, queryKeys.heldDownloads);
    // 新集整理入库：资源列表里对应版本的状态变为「已下载」
    refetchFresh(qc, ["releases"]);
    refetchFresh(qc, queryKeys.library);
    refetchFresh(qc, ["library-files"]);
    // 追番卡片上的「已下 N / 未看 N」也随之变化
    refetchFresh(qc, queryKeys.subscriptions);
    refetchFresh(qc, ["play-catalog"]);
  });
  // 播放器事件在根部处理：离开剧集页时关闭播放器，回来也不会显示过时的「正在播放」
  // 播放进度变化影响媒体库排序（最近播放的在前）与详情页「继续」的集数
  useTauriEvent("player-changed", () => {
    refetchFresh(qc, ["player"]);
    refetchFresh(qc, queryKeys.library);
    refetchFresh(qc, ["library-files"]);
    refetchFresh(qc, queryKeys.subscriptions);
    refetchFresh(qc, ["play-catalog"]);
  });
}

function useInvalidateSubscriptionData() {
  const qc = useQueryClient();
  return (animeId?: number, sub?: Subscription | null) => {
    // 先就地更新详情页，避免等待网络往返
    if (animeId != null && sub !== undefined) {
      qc.setQueryData<AnimeDetail>(queryKeys.anime(animeId), (old) => (old ? { ...old, subscription: sub } : old));
    }
    void qc.invalidateQueries({ queryKey: queryKeys.subscriptions });
    if (animeId != null) void qc.invalidateQueries({ queryKey: queryKeys.anime(animeId) });
    // 偏好改变会重新选源，资源列表、字幕组和下载任务都可能变化
    if (sub) {
      void qc.invalidateQueries({ queryKey: queryKeys.releases(sub.id) });
      void qc.invalidateQueries({ queryKey: ["release-groups", sub.id] });
    }
    void qc.invalidateQueries({ queryKey: queryKeys.downloads });
  };
}

export function useSubscribe() {
  const online = useIsOnlineMode();
  const { t } = useTranslation();
  const invalidate = useInvalidateSubscriptionData();
  return useMutation<Subscription, AppError, { anime: AnimeSummary; range: EpisodeRange | null }>({
    mutationFn: ({ anime, range }) => ipc.subscribe(anime.id, range),
    onSuccess: (sub, { anime }) => {
      invalidate(anime.id, sub);
      if (!online) useFollowWatch.getState().add(sub.id);
      toast.success(t("follow.followed", { name: displayName(sub.anime) }), t(online ? "follow.followedOnlineDesc" : "follow.followedDesc"));
    },
    onError: (e) => toast.error(t("follow.failed"), e.message),
  });
}

/** 指定字幕组模式：确认追番（草稿转正）。group 为 null 表示按自动选种追番 */
export function useConfirmSubscribe() {
  const { t } = useTranslation();
  const invalidate = useInvalidateSubscriptionData();
  return useMutation<Subscription, AppError, { draftId: number; group: string | null; version: string | null; range: EpisodeRange | null }>({
    mutationFn: ({ draftId, group, version, range }) => ipc.confirmSubscribe(draftId, group, version, range),
    onSuccess: (sub) => {
      invalidate(sub.animeId, sub);
      useFollowWatch.getState().add(sub.id);
      toast.success(t("follow.followed", { name: displayName(sub.anime) }), t("follow.followedDesc"));
    },
    onError: (e) => toast.error(t("follow.failed"), e.message),
  });
}

/** 中途更换字幕组：已下载完成的集保留，其余按新字幕组重新选 */
export function useSwitchGroup() {
  const { t } = useTranslation();
  const invalidate = useInvalidateSubscriptionData();
  return useMutation<Subscription, AppError, { id: number; group: string | null; version: string | null }>({
    mutationFn: ({ id, group, version }) => ipc.switchGroup(id, group, version),
    onSuccess: (sub) => {
      invalidate(sub.animeId, sub);
      toast.success(t("pickGroup.switched"));
    },
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });
}

/**
 * 按当前要求缺集、接受降级能补上时的提示内容。首次搜索完成后才检查；资源、已选集或接受的降级变化时重新检查，
 * 接受降级或取消追番后自然不再出现
 */
export function useDowngradeOffer(sub: Subscription | null | undefined) {
  // 下载降级只在资源库模式下有意义：在线追番模式不查询，切入在线后晚到的结果也不展示
  const online = useIsOnlineMode();
  const ready = !!sub && sub.status === "active" && sub.lastCheckedAt != null && !online;
  return useQuery<DowngradeOffer | null, AppError>({
    queryKey: ["downgrade-offer", sub?.id, sub?.lastCheckedAt, sub?.releaseCount, sub?.selectedEpisodes.length, sub?.downloadedEpisodes.length, sub?.acceptedDowngrade],
    queryFn: () => ipc.downgradeOffer(sub!.id),
    enabled: ready,
    staleTime: Infinity,
    select: (offer) => (online ? null : offer),
  });
}

export function useAcceptDowngrade() {
  const { t } = useTranslation();
  const invalidate = useInvalidateSubscriptionData();
  return useMutation<Subscription, AppError, { id: number; tiers: string[] }>({
    mutationFn: ({ id, tiers }) => ipc.acceptDowngrade(id, tiers),
    onSuccess: (sub) => {
      invalidate(sub.animeId, sub);
      toast.success(t("downgrade.accepted"));
    },
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });
}

export function useUnsubscribe() {
  const online = useIsOnlineMode();
  const { t } = useTranslation();
  const invalidate = useInvalidateSubscriptionData();
  return useMutation<void, AppError, Subscription | { sub: Subscription; deleteLibrary?: boolean }>({
    mutationFn: (input) => {
      const sub = "sub" in input ? input.sub : input;
      const deleteLibrary = "sub" in input ? input.deleteLibrary : undefined;
      return ipc.unsubscribe(sub.id, online ? "online" : "library", deleteLibrary);
    },
    onSuccess: (_, input) => {
      const sub = "sub" in input ? input.sub : input;
      invalidate(sub.animeId, null);
      toast.info(t("follow.unfollowed", { name: displayName(sub.anime) }));
    },
    onError: (e) => toast.error(t("common.errorTitle"), e.message),
  });
}

export function useUpdateSubscription() {
  const { t } = useTranslation();
  const invalidate = useInvalidateSubscriptionData();
  return useMutation<Subscription, AppError, { id: number; patch: SubscriptionPatch }>({
    mutationFn: ({ id, patch }) => ipc.updateSubscription(id, patch),
    // 订阅修改串行提交：连续改偏移和排除词时，后一个请求基于前一个的结果
    scope: { id: "subscription-update" },
    onSuccess: (sub) => invalidate(sub.animeId, sub),
    onError: (e) => {
      if (e.code !== "validation") toast.error(t("common.errorTitle"), e.message);
    },
  });
}

export function useRefreshSubscription() {
  const { t } = useTranslation();
  const invalidate = useInvalidateSubscriptionData();
  return useMutation<{ newReleases: number; selected: number }, AppError, Subscription>({
    mutationFn: (sub) => ipc.refreshSubscription(sub.id),
    onSuccess: (o, sub) => {
      invalidate(sub.animeId);
      toast.success(t("follow.refreshed"), o.selected > 0 ? t("follow.refreshedNew", { count: o.selected }) : t("follow.refreshedNone"));
    },
    onError: (e, sub) => {
      // 失败原因已写入订阅（上次检查时间、错误），重新读取以显示
      invalidate(sub.animeId);
      toast.error(t("follow.refreshFailed"), e.message);
    },
  });
}
