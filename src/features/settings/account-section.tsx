import { useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { ArrowLeft, BadgeCheck, KeyRound, LockKeyhole, LogOut, Mail, MessageCircleHeart, RefreshCw, Server, ShieldCheck, Sparkles, UserRound, type LucideIcon } from "lucide-react";
import { Illustration } from "@/components/illustration";
import { Button } from "@/components/ui/button";
import { Segmented } from "@/components/ui/segmented";
import { useCloudStatus } from "@/hooks/useCloudStatus";
import { revealField, useKeyboardSpace } from "@/hooks/useKeyboardSpace";
import { ipc } from "@/services/ipc";
import { queryKeys } from "@/services/queryClient";
import { isRemoteBackend } from "@/services/runtime";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import { cn } from "@/lib/utils";
import { Field, PasswordField, ReservedMessage, type FormMessage } from "./account-form";
import { NestedSections } from "./components";
import { SyncPanel } from "./sync-panel";

/** 与云服务接口一致的长度限制 */
const PASSWORD_MIN = 8;
const PASSWORD_MAX = 128;
const NAME_MAX = 20;
/** 同一邮箱隔多久才能重新获取验证码（秒），与服务端一致 */
const CODE_COOLDOWN = 60;
const CODE_LENGTH = 6;

/** reset：没登录时是忘记密码，已登录时是修改密码，都用邮件验证码 */
type Mode = "login" | "register" | "reset";

type FieldName = "email" | "code" | "password" | "confirm" | "name";
/** 出错的位置：某个字段，或整张表单（显示在提交按钮下面） */
interface Problem {
  field: FieldName | "form";
  text: string;
}

/** 后端错误显示在哪个字段下面；其余的都显示在提交按钮下面 */
const ERROR_FIELD: Partial<Record<string, FieldName>> = {
  cloudInvalidEmail: "email",
  cloudEmailTaken: "email",
  cloudInvalidCode: "code",
  cloudInvalidCredentials: "password",
  cloudPasswordLength: "password",
  cloudNameLength: "name",
};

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
    const at = Date.now();
    setNow(at);
    setUntil((prev) => ({ ...prev, [sentTo]: at + CODE_COOLDOWN * 1000 }));
  };
  return { left, start };
}

/**
 * AniNest 账号（ADR 0012）：可选登录，登录状态不过期。同步追番与进度、看和发云端弹幕需要登录，
 * 不登录也能使用全部其他功能；注册与改密码要填邮件验证码。服务端版整台服务器共用一个账号，卡片底部写明。播放页发弹幕时引导到这里（?focus=account）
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
  const [problem, setProblem] = useState<Problem | null>(null);
  const nested = useContext(NestedSections);
  const section = useRef<HTMLElement>(null);
  const inputs = useRef<Partial<Record<FieldName, HTMLInputElement | null>>>({});
  const formMessage = useRef<HTMLDivElement>(null);
  const keyboard = useKeyboardSpace(section);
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

  // 小屏上提示可能在可视区外：出错后滚到看得见的位置
  useEffect(() => {
    if (!problem) return;
    const el = problem.field === "form" ? formMessage.current : inputs.current[problem.field]?.closest("[data-field]");
    if (el) revealField(el);
  }, [problem]);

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
    setProblem(null);
  };

  /** 显示错误，并把光标放回要改的那一栏 */
  const fail = (field: Problem["field"], text: string) => {
    setProblem({ field, text });
    if (field !== "form") inputs.current[field]?.focus();
  };
  const failWith = (e: unknown) => {
    const err = e as AppError;
    const field = err.key ? ERROR_FIELD[err.key] : undefined;
    // 已登录时邮箱不可改，没有邮箱这一栏
    fail(field && inputs.current[field] ? field : "form", err.message);
  };

  const checkEmail = () => {
    if (account) return true;
    if (!email) return fail("email", t("settings.account.emailRequired")), false;
    if (inputs.current.email?.validity.typeMismatch) return fail("email", t("errors.cloudInvalidEmail")), false;
    return true;
  };

  const sendCode = async () => {
    if (mode === "login" || sending || cooldown.left > 0) return;
    if (!checkEmail()) return;
    setSending(true);
    setProblem(null);
    setCodeSent(false);
    try {
      await ipc.cloudSendCode(email, mode);
      cooldown.start(codeTarget);
      // 途中换了邮箱或切到别的表单：结果不属于现在这一页，不提示
      if (latestTarget.current === codeTarget) {
        setCodeSent(true);
        inputs.current.code?.focus();
      }
    } catch (e) {
      if (latestTarget.current === codeTarget) {
        const err = e as AppError;
        // 显示在按钮所在的这一栏；还没有验证码可填，不弹键盘
        if (err.key === "cloudInvalidEmail") failWith(err);
        else setProblem({ field: "code", text: err.message });
      }
    } finally {
      setSending(false);
    }
  };

  const submit = async () => {
    if (busy) return;
    if (!checkEmail()) return;
    if (mode === "login") {
      if (!password) return fail("password", t("settings.account.passwordRequired"));
    } else {
      // 按字符计数，与后端和服务端一致
      const n = [...name.trim()].length;
      const p = [...password].length;
      if (code.length !== CODE_LENGTH) return fail("code", t("settings.account.codeRequired"));
      if (p < PASSWORD_MIN || p > PASSWORD_MAX) return fail("password", t("errors.cloudPasswordLength"));
      if (password !== confirm) return fail("confirm", t("settings.account.passwordMismatch"));
      if (mode === "register" && (n < 1 || n > NAME_MAX)) return fail("name", t("errors.cloudNameLength"));
    }
    setBusy(true);
    setProblem(null);
    try {
      const user =
        mode === "login"
          ? await ipc.cloudLogin(email, password)
          : mode === "register"
            ? await ipc.cloudRegister(email, password, name.trim(), code)
            : await ipc.cloudResetPassword(email, code, password);
      switchMode("login");
      await qc.invalidateQueries({ queryKey: queryKeys.cloudStatus });
      // 登录前打开过的剧集没有云端弹幕，重新取
      void qc.invalidateQueries({ queryKey: queryKeys.danmakuAll });
      toast.success(mode === "reset" ? t("settings.account.passwordChanged") : t("settings.account.welcome", { name: user.displayName }));
    } catch (e) {
      // 途中切到了别的表单：这个错误不属于现在这一页
      if (latestTarget.current.startsWith(`${mode}|`)) failWith(e);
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

  const messageOf = (field: FieldName, hint?: string): FormMessage | null =>
    problem?.field === field ? { tone: "error", text: problem.text } : hint ? { tone: "hint", text: hint } : null;
  /** 改动某一栏后，那一栏和表单的错误就不再成立 */
  const edited = (field: FieldName) => setProblem((p) => (p && (p.field === field || p.field === "form") ? null : p));
  const register = (field: FieldName) => (el: HTMLInputElement | null) => {
    inputs.current[field] = el;
  };

  const sentText = mode === "reset" && !account ? t("settings.account.codeSentIfRegistered") : t("settings.account.codeSent");
  const submitText = mode === "login" ? t("settings.account.login") : mode === "register" ? t("settings.account.register") : t("settings.account.changePassword");

  const footnote = mode === "reset" ? t("settings.account.footnoteReset") : t("settings.account.footnote");

  const form = (
    <form
      noValidate
      className="flex min-w-0 flex-1 flex-col p-4 @xl:justify-center @xl:p-6"
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      {/* 输入框不随卡片拉满：一行只填一项，太宽反而显得笨重 */}
      <div className="mx-auto flex w-full max-w-sm flex-col @xl:max-w-80">
        {account ? (
          <p className="mb-5 text-[13px] text-fg-muted">{t("settings.account.resetHint")}</p>
        ) : mode === "reset" ? (
          <button type="button" onClick={() => switchMode("login")} className="mb-3 -ml-2 flex h-10 items-center gap-1.5 self-start rounded-lg px-2 text-[13px] text-fg-muted transition-colors hover:text-fg">
            <ArrowLeft aria-hidden className="size-4" />
            {t("settings.account.backToLogin")}
          </button>
        ) : (
          <div className="mb-7">
            <Segmented
              block
              aria-label={t("settings.account.mode")}
              value={mode}
              onChange={switchMode}
              options={[
                { value: "login", label: t("settings.account.login") },
                { value: "register", label: t("settings.account.register") },
              ]}
            />
          </div>
        )}
        {!account && (
          <Field
            ref={register("email")}
            type="email"
            autoComplete="email"
            label={t("settings.account.email")}
            icon={Mail}
            value={typedEmail}
            onChange={(e) => {
              setEmail(e.currentTarget.value);
              setCodeSent(false);
              // 验证码与邮箱对应：换了邮箱，验证码栏的错误也不再成立
              setProblem(null);
            }}
            message={messageOf("email")}
            reserve={[t("settings.account.emailRequired"), t("errors.cloudInvalidEmail"), ...(mode === "register" ? [t("errors.cloudEmailTaken")] : [])]}
          />
        )}
        {mode !== "login" && (
          <Field
            ref={register("code")}
            inputMode="numeric"
            autoComplete="one-time-code"
            label={t("settings.account.code")}
            icon={ShieldCheck}
            value={code}
            onChange={(e) => {
              setCode(e.currentTarget.value.replace(/\D/g, "").slice(0, CODE_LENGTH));
              edited("code");
            }}
            className="tabular-nums tracking-[0.12em]"
            message={messageOf("code", codeSent ? sentText : t("settings.account.codeHint"))}
            reserve={[
              sentText,
              t("settings.account.codeHint"),
              t("settings.account.codeRequired"),
              t("errors.cloudInvalidCode"),
              t("errors.cloudRateLimited"),
              t("errors.cloudMailUnavailable"),
              t("errors.cloudUnreachable"),
              t("errors.cloudServerError"),
              t("errors.cloudRequestFailed", { status: 500 }),
            ]}
            trailing={
              <SendButton loading={sending} left={cooldown.left} onClick={() => void sendCode()} />
            }
          />
        )}
        <PasswordField
          // 换表单时重新挂载，不沿用上一张表单的「显示密码」
          key={mode}
          ref={register("password")}
          autoComplete={mode === "login" ? "current-password" : "new-password"}
          maxLength={PASSWORD_MAX}
          label={mode === "reset" ? t("settings.account.newPassword") : t("settings.account.password")}
          icon={LockKeyhole}
          value={password}
          onChange={(e) => {
            setPassword(e.currentTarget.value);
            edited("password");
          }}
          message={messageOf("password", mode === "login" ? undefined : t("settings.account.passwordHint"))}
          aside={
            mode === "login" && (
              <button type="button" onClick={() => switchMode("reset")} className="relative shrink-0 text-xs leading-4 text-fg-muted transition-colors before:absolute before:-inset-x-2 before:-top-2 before:-bottom-1.5 hover:text-accent">
                {t("settings.account.forgot")}
              </button>
            )
          }
          reserve={mode === "login" ? [t("settings.account.passwordRequired"), t("errors.cloudInvalidCredentials")] : [t("settings.account.passwordHint"), t("errors.cloudPasswordLength")]}
        />
        {mode !== "login" && (
          <PasswordField
            key={`${mode}-confirm`}
            ref={register("confirm")}
            autoComplete="new-password"
            maxLength={PASSWORD_MAX}
            label={t("settings.account.passwordConfirm")}
            icon={LockKeyhole}
            value={confirm}
            onChange={(e) => {
              setConfirm(e.currentTarget.value);
              edited("confirm");
            }}
            message={messageOf("confirm")}
            reserve={[t("settings.account.passwordMismatch")]}
          />
        )}
        {mode === "register" && (
          <Field
            ref={register("name")}
            autoComplete="nickname"
            label={t("settings.account.name")}
            icon={UserRound}
            value={name}
            onChange={(e) => {
              setName(e.currentTarget.value);
              edited("name");
            }}
            message={messageOf("name", t("settings.account.nameHint"))}
            reserve={[t("settings.account.nameHint"), t("errors.cloudNameLength")]}
          />
        )}
        <Button type="submit" variant="primary" loading={busy} aria-label={submitText} className="h-10 w-full rounded-lg text-sm font-semibold mobile:text-[15px] mobile:h-11 touch:h-11">
          {submitText}
        </Button>
        {/* 平时是一句说明，出错时原位换成错误。放在最后：再长的错误也只会往下延伸，不影响上面的内容 */}
        <ReservedMessage ref={formMessage} message={problem?.field === "form" ? { tone: "error", text: problem.text } : { tone: "hint", text: footnote }} reserve={[footnote, t("errors.cloudUnreachable")]} className="mt-3.5 text-center" />
      </div>
    </form>
  );

  return (
    <section ref={section} id="settings-account" aria-label={t("settings.account.title")} className="animate-slide-up scroll-mt-6">
      {/* 手机二级页的顶栏已经写了标题 */}
      {!nested && <h2 className="mb-3 text-base font-bold">{t("settings.account.title")}</h2>}
      {/* 按卡片自身的宽度切换布局：桌面窗口、平板、手机横竖屏共用一套 */}
      <div className={cn("@container overflow-hidden rounded-xl bg-surface-2 shadow-card", nested && "border border-border")}>
        {account ? (
          <>
            <Profile name={account.displayName} email={account.email}>
              <Button variant="outline" size="sm" className="mobile:h-10" onClick={() => switchMode(mode === "reset" ? "login" : "reset")}>
                {mode !== "reset" && <KeyRound className="size-4" />}
                {mode === "reset" ? t("common.cancel") : t("settings.account.changePassword")}
              </Button>
              <Button variant="outline" size="sm" className="mobile:h-10" onClick={() => void logout()}>
                <LogOut className="size-4" />
                {t("settings.account.logout")}
              </Button>
            </Profile>
            {mode !== "reset" && <SyncPanel email={account.email} />}
            {mode === "reset" && <div className="mx-auto flex max-w-md border-t border-border @xl:border-t-0">{form}</div>}
          </>
        ) : (
          <div className="flex flex-col @xl:flex-row">
            <Welcome mode={mode} />
            {form}
          </div>
        )}
        {isRemoteBackend() && (
          <p className="flex items-start gap-2 border-t border-border px-4 py-3 text-xs leading-[18px] text-fg-muted @xl:px-5">
            <Server aria-hidden className="mt-0.5 size-3.5 shrink-0" />
            <span className="min-w-0">{t("settings.account.serverShared")}</span>
          </p>
        )}
      </div>
      {keyboard > 0 && <div aria-hidden style={{ height: keyboard }} />}
    </section>
  );
}

/** 验证码栏右侧的按钮：宽度按最长的文案固定，倒计时不会挤动输入框 */
function SendButton({ loading, left, onClick }: { loading: boolean; left: number; onClick: () => void }) {
  const { t } = useTranslation();
  const text = left > 0 ? t("settings.account.resendIn", { n: left }) : t("settings.account.sendCode");
  return (
    <Button variant="ghost" aria-label={text} size="sm" loading={loading} disabled={left > 0} onClick={onClick} className="relative mr-1 h-8.5 rounded-md before:absolute before:inset-x-0 before:-inset-y-1 bg-accent-soft px-2.5 text-accent tabular-nums hover:bg-accent-soft hover:text-accent-hover disabled:bg-transparent disabled:text-fg-muted disabled:opacity-100">
      <span className="grid *:[grid-area:1/1]">
        <span aria-hidden className="invisible">{t("settings.account.sendCode")}</span>
        <span aria-hidden className="invisible">{t("settings.account.resendIn", { n: CODE_COOLDOWN })}</span>
        <span>{text}</span>
      </span>
    </Button>
  );
}

/** 表单旁的品牌区：窄卡片在上方横排，宽卡片在左侧竖排 */
function Welcome({ mode }: { mode: Mode }) {
  const { t } = useTranslation();
  const title = mode === "login" ? t("settings.account.titleLogin") : mode === "register" ? t("settings.account.titleRegister") : t("settings.account.titleReset");
  const perks: [LucideIcon, string][] = [
    [RefreshCw, t("settings.account.perkSync")],
    [MessageCircleHeart, t("settings.account.perkDanmaku")],
    [BadgeCheck, t("settings.account.perkStay")],
  ];
  return (
    <div className="relative flex shrink-0 items-center gap-2 overflow-hidden bg-[linear-gradient(135deg,var(--sakura-soft),var(--accent-soft)_50%,var(--sky-soft))] py-3 pr-3 pl-5 @xl:w-60 @xl:flex-col @xl:justify-center @xl:gap-3 @xl:px-5 @xl:py-6">
      <Sparkles aria-hidden className="absolute top-3 right-24 size-3.5 animate-twinkle text-accent @xl:top-7 @xl:right-10 @xl:size-4" />
      <div className="min-w-0 flex-1 @xl:order-2 @xl:w-full @xl:flex-none">
        <h3 className="text-xl leading-7 font-bold @xl:text-center @xl:text-[22px]">{title}</h3>
        <p className={cn("mt-1 text-xs leading-[18px] text-fg-muted", mode !== "reset" && "@xl:hidden")}>{mode === "reset" ? t("settings.account.resetHint") : t("settings.account.hint")}</p>
        {mode !== "reset" && (
          <ul className="mx-auto mt-3 hidden w-fit flex-col gap-2.5 @xl:flex">
            {perks.map(([Icon, text]) => (
              <li key={text} className="flex items-start gap-2.5 text-[13px] leading-5 text-fg-muted">
                <Icon aria-hidden strokeWidth={1.75} className="mt-0.5 size-4 shrink-0 text-accent" />
                {text}
              </li>
            ))}
          </ul>
        )}
      </div>
      <Illustration name={mode === "register" ? "subscription" : "library"} className="size-24 @xl:order-1 @xl:size-36" />
    </div>
  );
}

/** 已登录：头像、昵称、邮箱与账号操作 */
function Profile({ name, email, children }: { name: string; email: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-4 bg-[linear-gradient(135deg,var(--sakura-soft),var(--accent-soft)_50%,var(--sky-soft))] p-4 @xl:flex-row @xl:items-center @xl:px-5">
      <div className="flex min-w-0 flex-1 items-center gap-3.5">
        <span aria-hidden className="flex size-13 shrink-0 items-center justify-center rounded-full bg-accent text-xl font-bold text-accent-fg shadow-card">
          {[...name][0]?.toUpperCase()}
        </span>
        <div className="min-w-0">
          <div className="truncate text-[17px] font-semibold">{name}</div>
          <div data-selectable title={email} className="truncate text-[13px] text-fg-muted">
            {email}
          </div>
        </div>
      </div>
      <div className="grid grid-cols-2 gap-2 @xl:flex @xl:shrink-0">{children}</div>
    </div>
  );
}
