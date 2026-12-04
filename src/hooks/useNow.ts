import { useEffect, useState } from "react";

/** 当前时刻，每隔 `intervalMs` 更新一次（用于「已更新」这类随时间变化的文字） */
export function useNow(intervalMs = 60_000): Date {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const id = window.setInterval(() => setNow(new Date()), intervalMs);
    return () => window.clearInterval(id);
  }, [intervalMs]);
  return now;
}
