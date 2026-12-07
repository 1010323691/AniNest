import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { KeyRound } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { FieldMessage } from "@/components/ui/field-message";
import { LogoMark } from "@/components/logo";
import { auth, UNAUTHORIZED_EVENT } from "@/services/ipc";
import { queryClient } from "@/services/queryClient";
import type { AppError, AuthStatus } from "@/types/app";

/**
 * 网页版访问控制：还没设置密码时先设置，未登录时显示登录页，登录后才渲染应用。
 * 会话失效（任何接口返回 401）时切回登录页。
 */
export function AuthGate({
  children,
  header,
  footer,
}: {
  children: ReactNode;
  header?: ReactNode;
  footer?: ReactNode;
}) {
  const [status, setStatus] = useState<AuthStatus | null>(null);
  const [loadError, setLoadError] = useState(false);
  /** 曾经进入过应用：会话中途失效后重新登录时整页刷新，恢复后台事件连接 */
  const entered = useRef(false);

  const load = useCallback(() => {
    setLoadError(false);
    auth.status().then(setStatus, () => setLoadError(true));
  }, []);

  useEffect(() => {
    load();
    const onUnauthorized = () => load();
    window.addEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
    return () => window.removeEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
  }, [load]);

  if (status?.authenticated) {
    entered.current = true;
    return <>{children}</>;
  }
  return (
    <div className="flex min-h-screen flex-col bg-surface mobile:min-h-dvh mobile:pt-[env(safe-area-inset-top)] mobile:pb-[env(safe-area-inset-bottom)]">
      {header}
      <div className="flex flex-1 flex-col items-center justify-center gap-4 p-6 mobile:justify-start mobile:px-4 mobile:pt-[12vh]">
        {loadError ? (
          <RetryCard onRetry={load} />
        ) : status ? (
          <PasswordCard
            status={status}
            onDone={() => {
              if (entered.current) return window.location.reload();
              // 登录前失败的查询（401）全部重来
              void queryClient.resetQueries();
              load();
            }}
          />
        ) : null}
        {footer}
      </div>
    </div>
  );
}

function RetryCard({ onRetry }: { onRetry: () => void }) {
  const { t } = useTranslation();
  return (
    <div className="w-[min(380px,92vw)] rounded-2xl border border-border bg-surface-2 p-6 text-center shadow-pop">
      <p className="text-[13px] text-fg-muted mobile:text-[15px]">{t("auth.loadFailed")}</p>
      <Button className="mt-4 mobile:h-12 mobile:w-full" variant="primary" onClick={onRetry}>
        {t("common.retry")}
      </Button>
    </div>
  );
}

function PasswordCard({ status, onDone }: { status: AuthStatus; onDone: () => void }) {
  const { t } = useTranslation();
  const setup = status.mode === "setup";
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    if (setup && password.length < status.minLength) return setError(t("errors.authTooShort", { min: status.minLength }));
    if (setup && password !== confirm) return setError(t("auth.mismatch"));
    setBusy(true);
    setError(undefined);
    try {
      await (setup ? auth.setup(password) : auth.login(password));
      onDone();
    } catch (err) {
      setError((err as AppError).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <form onSubmit={(e) => void submit(e)} className="flex w-[min(380px,92vw)] flex-col rounded-2xl border border-border bg-surface-2 p-6 shadow-pop mobile:w-full mobile:max-w-[420px] mobile:border-0 mobile:bg-transparent mobile:p-2 mobile:shadow-none">
      <div className="mb-4 flex items-center gap-2">
        <LogoMark className="size-8 mobile:size-11" />
        <h1 className="text-lg font-semibold mobile:text-[22px] mobile:font-bold">{setup ? t("auth.setupTitle") : t("auth.loginTitle")}</h1>
      </div>
      <p className="mb-4 text-[13px] leading-relaxed text-fg-muted mobile:mb-6 mobile:text-[15px]">{setup ? t("auth.setupDesc") : t("auth.loginDesc")}</p>
      <label htmlFor="auth-password" className="mb-1.5 text-[13px] mobile:text-[15px]">
        {t("auth.password")}
      </label>
      <Input
        id="auth-password"
        type="password"
        autoFocus
        autoComplete={setup ? "new-password" : "current-password"}
        value={password}
        invalid={!!error}
        onChange={(e) => {
          setPassword(e.target.value);
          setError(undefined);
        }}
      />
      {setup && (
        <>
          <label htmlFor="auth-confirm" className="mt-3 mb-1.5 text-[13px] mobile:text-[15px]">
            {t("auth.confirm")}
          </label>
          <Input
            id="auth-confirm"
            type="password"
            autoComplete="new-password"
            value={confirm}
            invalid={!!error}
            onChange={(e) => {
              setConfirm(e.target.value);
              setError(undefined);
            }}
          />
        </>
      )}
      <FieldMessage hint={setup ? t("auth.setupHint", { min: status.minLength }) : undefined} error={error} />
      <Button type="submit" variant="primary" className="mt-4 mobile:mt-6 mobile:h-12 mobile:text-base" loading={busy} disabled={busy || !password}>
        <KeyRound />
        {setup ? t("auth.setupSubmit") : t("auth.loginSubmit")}
      </Button>
    </form>
  );
}
