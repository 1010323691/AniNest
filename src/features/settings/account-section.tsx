import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { KeyRound, LogOut } from "lucide-react";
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
/** 同一邮箱隔多久才能重新获取验证码（秒），与服务端一致 */
const CODE_COOLDOWN = 60;

/** reset：没登录时是忘记密码，已登录时是修改密码，都用邮件验证码 */
type Mode = "login" | "register" | "reset";

/** 验证码的重发倒计时：按用途和邮箱分别记，换了邮箱可以马上获取，换回来接着倒数 */
function useCodeCooldown(target: string) {
  const [until, setUntil] = useState<Record<string, number>>({});
  const [now, setNow] = useState(() => Date.now());
  const left = Math.max(0, Math.ceil(((until[target] ?? 0) - now) / 1000));
  useEffect(() => {
    if (left <= 0) return;
    const timer = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(timer);
  }, [left]);
  const start = (sentTo: string) => {
    setNow(Date.now());
    setUntil((prev) => ({ ...prev, [sentTo]: Date.now() + CODE_COOLDOWN * 1000 }));
  };
  return { left, start };
}

/**
 * AniNest 账号（ADR 0012）：可选登录，登录状态不过期。看、发云端弹幕需要登录，
 * 不登录也能使用全部其他功能；注册与改密码要填邮件验证码。播放页发弹幕时引导到这里（?focus=account）
 */
export function AccountSection() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const status = useCloudStatus();
  const [params] = useSearchParams();
  const [mode, setMode] = useState<Mode>("login");
  const [typedEmail, setEmail] = useState("");
  const [code, setCode] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [sending, setSending] = useState(false);
  const [codeSent, setCodeSent] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const focus = params.get("focus") === "account";
  const account = status.data?.account ?? null;
  // 已登录时只能改自己这个账号的密码
  const email = account?.email ?? typedEmail.trim();
  const codeTarget = `${mode}|${email.toLowerCase()}`;
  const cooldown = useCodeCooldown(codeTarget);
  const latestTarget = useRef(codeTarget);
  useEffect(() => {
    latestTarget.current = codeTarget;
  }, [codeTarget]);

  useEffect(() => {
    if (!focus || !status.data?.available) return;
    const frame = requestAnimationFrame(() => document.getElementById("settings-account")?.scrollIntoView({ behavior: "smooth", block: "start" }));
    return () => cancelAnimationFrame(frame);
  }, [focus, status.data?.available]);

  if (!status.data?.available) return null;

  const switchMode = (next: Mode) => {
    setMode(next);
    setPassword("");
    setConfirm("");
    setCode("");
    setCodeSent(false);
    setError(null);
  };

  const sendCode = async () => {
    if (mode === "login" || sending || cooldown.left > 0) return;
    if (!email) return setError(t("settings.account.emailRequired"));
    setSending(true);
    setError(null);
    setCodeSent(false);
    try {
      await ipc.cloudSendCode(email, mode);
      cooldown.start(codeTarget);
      // 途中换了邮箱或切到别的表单：结果不属于现在这一页，不提示
      if (latestTarget.current === codeTarget) setCodeSent(true);
    } catch (e) {
      if (latestTarget.current === codeTarget) setError((e as AppError).message);
    } finally {
      setSending(false);
    }
  };

  const submit = async () => {
    if (busy) return;
    if (mode !== "login") {
      // 按字符计数，与后端和服务端一致
      const n = [...name.trim()].length;
      const p = [...password].length;
      if (password !== confirm) return setError(t("settings.account.passwordMismatch"));
      if (p < PASSWORD_MIN || p > PASSWORD_MAX) return setError(t("errors.cloudPasswordLength"));
      if (mode === "register" && (n < 1 || n > NAME_MAX)) return setError(t("errors.cloudNameLength"));
    }
    setBusy(true);
    setError(null);
    try {
      const user =
        mode === "login"
          ? await ipc.cloudLogin(email, password)
          : mode === "register"
            ? await ipc.cloudRegister(email, password, name.trim(), code.trim())
            : await ipc.cloudResetPassword(email, code.trim(), password);
      switchMode("login");
      await qc.invalidateQueries({ queryKey: queryKeys.cloudStatus });
      // 登录前打开过的剧集没有云端弹幕，重新取
      void qc.invalidateQueries({ queryKey: queryKeys.danmakuAll });
      toast.success(mode === "reset" ? t("settings.account.passwordChanged") : t("settings.account.welcome", { name: user.displayName }));
    } catch (e) {
      setError((e as AppError).message);
    } finally {
      setBusy(false);
    }
  };

  const logout = async () => {
    try {
      await ipc.cloudLogout();
      switchMode("login");
      qc.removeQueries({ queryKey: queryKeys.danmakuAll });
      await qc.invalidateQueries({ queryKey: queryKeys.cloudStatus });
    } catch (e) {
      toast.error(t("common.errorTitle"), (e as AppError).message);
    }
  };

  return (
    <SettingsSection id="settings-account" title={t("settings.account.title")}>
      {account && (
        <SettingRow label={account.displayName} hint={account.email}>
          <Button variant="outline" size="sm" onClick={() => switchMode(mode === "reset" ? "login" : "reset")}>
            {mode !== "reset" && <KeyRound className="size-4" />}
            {mode === "reset" ? t("common.cancel") : t("settings.account.changePassword")}
          </Button>
          <Button variant="outline" size="sm" onClick={() => void logout()}>
            <LogOut className="size-4" />
            {t("settings.account.logout")}
          </Button>
        </SettingRow>
      )}
      {(!account || mode === "reset") && (
        <form
          className="flex flex-col gap-3 px-5 py-4 mobile:px-4"
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          <p className="text-[13px] text-fg-muted">{mode === "reset" ? t("settings.account.resetHint") : t("settings.account.hint")}</p>
          {!account && (
            <Input
              type="email"
              autoComplete="email"
              required
              aria-label={t("settings.account.email")}
              placeholder={t("settings.account.email")}
              value={typedEmail}
              onChange={(e) => {
                setEmail(e.currentTarget.value);
                setCodeSent(false);
              }}
              className="h-9 mobile:h-11 mobile:text-base"
            />
          )}
          {mode !== "login" && (
            <div className="flex gap-2">
              <Input
                required
                inputMode="numeric"
                autoComplete="one-time-code"
                aria-label={t("settings.account.code")}
                placeholder={t("settings.account.code")}
                value={code}
                onChange={(e) => setCode(e.currentTarget.value.replace(/\D/g, "").slice(0, 6))}
                className="h-9 min-w-0 flex-1 mobile:h-11 mobile:text-base"
              />
              <Button type="button" variant="outline" disabled={sending || cooldown.left > 0} onClick={() => void sendCode()} className="h-9 min-w-28 shrink-0 tabular-nums mobile:h-11">
                {cooldown.left > 0 ? t("settings.account.resendIn", { n: cooldown.left }) : t("settings.account.sendCode")}
              </Button>
            </div>
          )}
          {codeSent && (
            <p role="status" className="text-[13px] text-fg-muted">
              {t(mode === "reset" && !account ? "settings.account.codeSentIfRegistered" : "settings.account.codeSent", { email })}
            </p>
          )}
          <Input
            type="password"
            autoComplete={mode === "login" ? "current-password" : "new-password"}
            required
            minLength={mode === "login" ? undefined : PASSWORD_MIN}
            maxLength={PASSWORD_MAX}
            aria-label={mode === "reset" ? t("settings.account.newPassword") : t("settings.account.password")}
            placeholder={mode === "reset" ? t("settings.account.newPassword") : mode === "register" ? t("settings.account.passwordNew") : t("settings.account.password")}
            value={password}
            onChange={(e) => setPassword(e.currentTarget.value)}
            className="h-9 mobile:h-11 mobile:text-base"
          />
          {mode !== "login" && (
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
          <div className="flex flex-wrap items-center gap-3">
            <Button type="submit" variant="primary" disabled={busy} className="mobile:h-11 mobile:flex-1">
              {mode === "login" ? t("settings.account.login") : mode === "register" ? t("settings.account.register") : t("settings.account.changePassword")}
            </Button>
            {!account && (
              <button type="button" className="text-[13px] text-accent hover:underline" onClick={() => switchMode(mode === "login" ? "register" : "login")}>
                {mode === "login" ? t("settings.account.toRegister") : mode === "register" ? t("settings.account.toLogin") : t("settings.account.backToLogin")}
              </button>
            )}
            {!account && mode === "login" && (
              <button type="button" className="text-[13px] text-accent hover:underline" onClick={() => switchMode("reset")}>
                {t("settings.account.forgot")}
              </button>
            )}
          </div>
        </form>
      )}
    </SettingsSection>
  );
}
