import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import { refetchBangumiData } from "@/hooks/useSourceStatus";
import type { AppError } from "@/types/app";
import type { Settings, SettingsPatch } from "@/types/settings";

export function useSettings() {
  return useQuery<Settings, AppError>({ queryKey: queryKeys.settings, queryFn: ipc.getSettings, staleTime: Infinity });
}

function merge(base: Settings, patch: SettingsPatch): Settings {
  const next = { ...base } as Record<string, unknown>;
  for (const [section, values] of Object.entries(patch)) {
    next[section] = { ...(base[section as keyof Settings] as object), ...values };
  }
  return next as unknown as Settings;
}

function pendingSaves(qc: QueryClient) {
  return qc.isMutating({ predicate: (m) => m.options.scope?.id === "settings" });
}

type Patch = <K extends keyof Settings>(section: K, values: Partial<Settings[K]>) => Promise<Settings | undefined>;

/**
 * 修改即保存：只提交改动的字段，按顺序串行执行（scope），乐观更新界面；
 * 失败时以后端为准重新读取，不会回滚到过期快照。
 */
export function useUpdateSettings() {
  const qc = useQueryClient();
  const { t } = useTranslation();

  const mutation = useMutation<Settings, AppError, SettingsPatch>({
    mutationFn: ipc.updateSettings,
    scope: { id: "settings" },
    onMutate: async (patch) => {
      await qc.cancelQueries({ queryKey: queryKeys.settings });
      qc.setQueryData<Settings>(queryKeys.settings, (cur) => (cur ? merge(cur, patch) : cur));
    },
    onError: (err) => {
      // 后面还有排队的保存时不重新读取：那次读取可能比后续保存晚返回，用旧值盖掉新值；
      // 最后一次保存的结果（成功写入或失败后重新读取）才是准的
      if (pendingSaves(qc) <= 1) void qc.invalidateQueries({ queryKey: queryKeys.settings });
      if (err.code !== "validation") toast.error(t("settings.saveFailed"), err.message);
    },
    onSuccess: (saved, patch) => {
      // 仍有排队中的修改时不覆盖乐观状态，避免界面闪回
      if (pendingSaves(qc) <= 1) {
        qc.setQueryData(queryKeys.settings, saved);
      }
      // 是否包含 WEB 条目决定搜索结果：改后重新搜索
      if (patch.network && "bangumiWeb" in patch.network) {
        void qc.invalidateQueries({ queryKey: ["search"] });
      }
      // 换了代理或备用源：不再等之前卡着的请求，回到发现页、时间表时立即按新设置重取
      if (patch.network && ["proxyUrl", "bangumiMirror", "bangumiApiUrl", "bangumiImageUrl"].some((k) => k in patch.network!)) {
        void refetchBangumiData(qc);
      }
    },
  });

  const patch: Patch = async (section, values) => {
    try {
      return await mutation.mutateAsync({ [section]: values } as SettingsPatch);
    } catch {
      return undefined;
    }
  };

  return { patch, error: mutation.error, isPending: mutation.isPending, reset: mutation.reset };
}

export function useResetSettings() {
  const qc = useQueryClient();
  const { t } = useTranslation();
  return useMutation<Settings, AppError>({
    mutationFn: ipc.resetSettings,
    scope: { id: "settings" },
    onSuccess: (saved) => {
      qc.setQueryData(queryKeys.settings, saved);
      toast.success(t("settings.resetDone"));
    },
    onError: (err) => toast.error(t("settings.saveFailed"), err.message),
  });
}
