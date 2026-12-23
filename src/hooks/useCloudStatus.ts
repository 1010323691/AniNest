import { useQuery } from "@tanstack/react-query";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";

/**
 * 云服务状态：没接入云服务的版本（自部署）不显示账号相关内容。
 * 心跳或发弹幕可能在后台清掉失效的登录，所以挂载与窗口回到前台时重读（只读本机记录，不发网络请求）
 */
export function useCloudStatus() {
  return useQuery({ queryKey: queryKeys.cloudStatus, queryFn: ipc.cloudStatus, staleTime: 0, refetchOnWindowFocus: true, retry: false });
}
