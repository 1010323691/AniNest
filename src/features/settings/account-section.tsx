import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { LogOut } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import { SettingRow, SettingsSection } from "./components";

/**
 * 云服务状态：没接入云服务的版本（自部署）不显示账号相关内容。
 * 心跳或发弹幕可能在后台清掉失效的登录，所以挂载与窗口回到前台时重读（只读本机记录，不发网络请求）
 */
export function useCloudStatus() {
  return useQuery({ queryKey: queryKeys.cloudStatus, queryFn: ipc.cloudStatus, staleTime: 0, refetchOnWindowFocus: true, retry: false });
}

/** 与云服务接口一致的长度限制 */
const PASSWORD_MIN = 8;
const PASSWORD_MAX = 128;
const NAME_MAX = 20;

/**
 * AniNest 账号（ADR 0012）：可选登录，登录状态不过期。看、发云端弹幕需要登录，
 * 不登录也能使用全部其他功能；播放页发弹幕时引导到这里（?focus=account）
 */
export function AccountSection() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const status = useCloudStatus();
  const [params] = useSearchParams();
  const [mode, setMode] = useState<"login" | "register">("login");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const focus = params.get("focus") === "account";

  useEffect(() => {
    if (!focus || !status.data?.available) return;
    const frame = requestAnimationFrame(() => document.getElementById("settings-account")?.scrollIntoView({ behavior: "smooth", block: "start" }));
    return () => cancelAnimationFrame(frame);
  }, [focus, status.data?.available]);

  if (!status.data?.available) return null;
  const account = status.data.account;

  const submit = async () => {
    if (busy) return;
    if (mode === "register") {
      // 按字符计数，与后端和服务端一致
      const n = [...name.trim()].length;
      const p = [...password].length;
      if (password !== confirm) return setError(t("settings.account.passwordMismatch"));
      if (p < PASSWORD_MIN || p > PASSWORD_MAX) return setError(t("errors.cloudPasswordLength"));
      if (n < 1 || n > NAME_MAX) return setError(t("errors.cloudNameLength"));
    }
    setBusy(true);
    setError(null);
    try {
      const user = mode === "login" ? await ipc.cloudLogin(email.trim(), password) : await ipc.cloudRegister(email.trim(), password, name.trim());
      setPassword("");
      setConfirm("");
      await qc.invalidateQueries({ queryKey: queryKeys.cloudStatus });
      // 登录前打开过的剧集没有云端弹幕，重新取
      void qc.invalidateQueries({ queryKey: queryKeys.danmakuAll });
      toast.success(t("settings.account.welcome", { name: user.displayName }));
    } catch (e) {
      setError((e as AppError).message);
    } finally {
      setBusy(false);
    }
  };

  const logout = async () => {
    try {
      await ipc.cloudLogout();
      qc.removeQueries({ queryKey: queryKeys.danmakuAll });
      await qc.invalidateQueries({ queryKey: queryKeys.cloudStatus });
    } catch (e) {
      toast.error(t("common.errorTitle"), (e as AppError).message);
    }
  };

  return (
    <SettingsSection id="settings-account" title={t("settings.account.title")}>
      {account ? (
        <SettingRow label={account.displayName} hint={account.email}>
          <Button variant="outline" size="sm" onClick={() => void logout()}>
            <LogOut className="size-4" />
            {t("settings.account.logout")}
          </Button>
        </SettingRow>
      ) : (
        <form
          className="flex flex-col gap-3 px-5 py-4 mobile:px-4"
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          <p className="text-[13px] text-fg-muted">{t("settings.account.hint")}</p>
          <Input type="email" autoComplete="email" required aria-label={t("settings.account.email")} placeholder={t("settings.account.email")} value={email} onChange={(e) => setEmail(e.currentTarget.value)} className="h-9 mobile:h-11 mobile:text-base" />
          <Input
            type="password"
            autoComplete={mode === "login" ? "current-password" : "new-password"}
            required
            minLength={mode === "register" ? PASSWORD_MIN : undefined}
            maxLength={PASSWORD_MAX}
            aria-label={t("settings.account.password")}
            placeholder={mode === "register" ? t("settings.account.passwordNew") : t("settings.account.password")}
            value={password}
            onChange={(e) => setPassword(e.currentTarget.value)}
            className="h-9 mobile:h-11 mobile:text-base"
          />
          {mode === "register" && (
            <Input
              type="password"
              autoComplete="new-password"
              required
              maxLength={PASSWORD_MAX}
              aria-label={t("settings.account.passwordConfirm")}
              placeholder={t("settings.account.passwordConfirm")}
              value={confirm}
              onChange={(e) => {
                setConfirm(e.currentTarget.value);
                setError(null);
              }}
              className="h-9 mobile:h-11 mobile:text-base"
            />
          )}
          {mode === "register" && (
            <Input required maxLength={NAME_MAX} aria-label={t("settings.account.name")} placeholder={t("settings.account.name")} value={name} onChange={(e) => setName(e.currentTarget.value)} className="h-9 mobile:h-11 mobile:text-base" />
          )}
          {error && (
            <p role="alert" className="text-[13px] text-danger">
              {error}
            </p>
          )}
          <div className="flex items-center gap-3">
            <Button type="submit" variant="primary" disabled={busy} className="mobile:h-11 mobile:flex-1">
              {mode === "login" ? t("settings.account.login") : t("settings.account.register")}
            </Button>
            <button
              type="button"
              className="text-[13px] text-accent hover:underline"
              onClick={() => {
                setMode(mode === "login" ? "register" : "login");
                setConfirm("");
                setError(null);
              }}
            >
              {mode === "login" ? t("settings.account.toRegister") : t("settings.account.toLogin")}
            </button>
          </div>
        </form>
      )}
    </SettingsSection>
  );
}
