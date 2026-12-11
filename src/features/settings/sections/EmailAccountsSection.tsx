import { useRef, useState } from "react";

import { Button, Input, cn } from "../../../components/ui";
import {
  deleteEmailAccount,
  retryInboxReadBack,
  saveEmailAccount,
  testEmailAccount,
  type EmailAccountInput,
  type EmailAccountStatus,
  type EmailTls,
  type InboxReadBackStatus,
} from "../../../lib/api";
import { formatDate } from "../../../lib/format";
import {
  MAX_EMAIL_ACCOUNTS,
  canAddAccount,
  defaultPort,
  describeServer,
  suggestServer,
} from "../emailAccounts";
import Section from "../Section";

/**
 * 邮箱账户与已读同步。
 *
 * 两件事挨着放：已读回写靠的就是这里配的账户和授权码，出问题时用户要能在同一屏
 * 看到「账户还在不在」和「哪些记录没写回去」。
 */

/** 表单里的端口保持字符串，用户在输入过程中可以清空，提交时再转数字。 */
interface EmailForm {
  address: string;
  password: string;
  host: string;
  port: string;
  tls: EmailTls;
  mailbox: string;
}

const emptyEmailForm: EmailForm = {
  address: "",
  password: "",
  host: "",
  port: String(defaultPort("implicit")),
  tls: "implicit",
  mailbox: "INBOX",
};

interface EmailAccountsSectionProps {
  accounts: EmailAccountStatus[];
  onAccounts: (next: EmailAccountStatus[]) => void;
  readBack: InboxReadBackStatus;
  onReadBack: (next: InboxReadBackStatus) => void;
  onReload: () => Promise<void>;
  onError: (message: string | null) => void;
  onNotice: (message: string | null) => void;
}

function EmailAccountsSection({
  accounts,
  onAccounts,
  readBack,
  onReadBack,
  onReload,
  onError,
  onNotice,
}: EmailAccountsSectionProps) {
  const [emailForm, setEmailForm] = useState<EmailForm>(emptyEmailForm);
  /** null 表示正在新增；有值表示在编辑这个账户（地址与服务器锁住）。 */
  const [emailEditingId, setEmailEditingId] = useState<string | null>(null);
  const [emailFormOpen, setEmailFormOpen] = useState(false);
  const [emailBusy, setEmailBusy] = useState(false);
  const [emailConfirmId, setEmailConfirmId] = useState<string | null>(null);
  const [emailMessage, setEmailMessage] = useState<string | null>(null);
  const [emailFailed, setEmailFailed] = useState(false);
  const [readBackBusy, setReadBackBusy] = useState(false);
  /** 主机被手填过后不再跟着地址自动改写。 */
  const emailHostTouched = useRef(false);

  function openAddEmail() {
    setEmailForm(emptyEmailForm);
    setEmailEditingId(null);
    emailHostTouched.current = false;
    setEmailConfirmId(null);
    setEmailFormOpen(true);
    setEmailMessage(null);
    setEmailFailed(false);
  }

  function openEditEmail(account: EmailAccountStatus) {
    setEmailEditingId(account.id);
    setEmailForm({
      address: account.address,
      password: "",
      host: account.host,
      port: String(account.port),
      tls: account.tls,
      mailbox: account.mailbox,
    });
    // 编辑时地址与服务器锁住，不进预填分支。
    emailHostTouched.current = true;
    setEmailConfirmId(null);
    setEmailFormOpen(true);
    setEmailMessage(null);
    setEmailFailed(false);
  }

  function closeEmailForm() {
    setEmailFormOpen(false);
    setEmailEditingId(null);
    setEmailMessage(null);
    setEmailFailed(false);
  }

  function updateEmailAddress(value: string) {
    setEmailForm((current) => {
      const next = { ...current, address: value };
      // 只在新增且主机没被手填过时跟着域名预填，避免覆盖用户自己改的服务器。
      if (emailEditingId === null && !emailHostTouched.current) {
        const suggestion = suggestServer(value);
        if (suggestion) {
          next.host = suggestion.host;
          next.port = String(suggestion.port);
        }
      }
      return next;
    });
  }

  function updateEmailTls(tls: EmailTls) {
    setEmailForm((current) => ({
      ...current,
      tls,
      // 端口还是上一个模式的默认值（或为空）时跟着切，手填过的端口不动。
      port:
        current.port === "" || current.port === String(defaultPort(current.tls))
          ? String(defaultPort(tls))
          : current.port,
    }));
  }

  /** 表单 → IPC 入参：授权码留空时传 null，后端回落到已保存的凭据。 */
  function emailInput(): EmailAccountInput {
    // 端口留空交给后端按加密方式补默认值；填了 0 就原样送过去让后端拒绝，
    // 这里不替用户改成默认端口，否则「端口写错」会变成一件看不见的事。
    const portText = emailForm.port.trim();
    const port = portText === "" ? null : Number(portText);
    return {
      address: emailForm.address.trim(),
      password: emailForm.password.trim() || null,
      host: emailForm.host.trim(),
      port: port !== null && Number.isInteger(port) ? port : null,
      tls: emailForm.tls,
      mailbox: emailForm.mailbox.trim() || null,
    };
  }

  const emailAddressReady = emailForm.address.trim().includes("@");
  const emailHostReady = emailForm.host.trim().length > 0;
  // 新增账户必须填授权码；编辑时留空表示沿用已保存的值。
  const emailPasswordReady = emailEditingId !== null || emailForm.password.trim().length > 0;
  const emailSubmittable = emailAddressReady && emailHostReady && emailPasswordReady;

  async function testEmail() {
    if (emailBusy || !emailSubmittable) return;
    setEmailBusy(true);
    setEmailMessage(null);
    setEmailFailed(false);
    try {
      const probe = await testEmailAccount(emailInput());
      setEmailMessage(`连接成功：邮箱里共 ${probe.mailboxTotal} 封邮件。`);
    } catch (probeError) {
      setEmailFailed(true);
      setEmailMessage(
        probeError instanceof Error ? probeError.message : "连接失败，请检查地址与授权码。",
      );
    } finally {
      setEmailBusy(false);
    }
  }

  async function submitEmailAccount(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (emailBusy || !emailSubmittable) return;
    setEmailBusy(true);
    setEmailMessage(null);
    setEmailFailed(false);
    try {
      const saved = await saveEmailAccount(emailInput());
      setEmailFormOpen(false);
      setEmailEditingId(null);
      setEmailMessage(`已保存 ${saved.address}，最近 14 天的邮件会自动同步进来。`);
      await onReload();
    } catch (saveError) {
      setEmailFailed(true);
      setEmailMessage(
        saveError instanceof Error ? saveError.message : "保存邮箱账户失败，请重试。",
      );
    } finally {
      setEmailBusy(false);
    }
  }

  async function removeEmailAccount(account: EmailAccountStatus) {
    if (emailBusy) return;
    setEmailBusy(true);
    setEmailMessage(null);
    setEmailFailed(false);
    try {
      const remaining = await deleteEmailAccount(account.id);
      setEmailConfirmId(null);
      if (emailEditingId === account.id) {
        setEmailFormOpen(false);
        setEmailEditingId(null);
      }
      setEmailMessage(`已删除 ${account.address}，历史邮件保留在收件箱。`);
      if (remaining.length === 0) {
        setEmailForm(emptyEmailForm);
        emailHostTouched.current = false;
        setEmailFormOpen(true);
      }
      onAccounts(remaining);
    } catch (removeError) {
      setEmailFailed(true);
      setEmailMessage(
        removeError instanceof Error ? removeError.message : "删除邮箱账户失败，请重试。",
      );
    } finally {
      setEmailBusy(false);
    }
  }

  async function retryReadBack() {
    if (readBackBusy) return;
    setReadBackBusy(true);
    onError(null);
    onNotice(null);
    try {
      const status = await retryInboxReadBack();
      onReadBack(status);
      onNotice(
        status.blocked === 0
          ? "已重新加入同步队列，稍后自动重试。"
          : "仍有记录没有通过，请确认 Token 权限后重试。",
      );
    } catch (retryError) {
      onError(retryError instanceof Error ? retryError.message : "重试已读同步失败。");
    } finally {
      setReadBackBusy(false);
    }
  }

  return (
    <>
      <Section title="邮箱账户">
        {accounts.length === 0 ? (
          <p className="text-sm text-muted-foreground">还没有邮箱账户</p>
        ) : (
          <div className="divide-y divide-border border-t border-border">
            {accounts.map((account) => (
              <div key={account.id} className="py-2.5">
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="min-w-0">
                    <p className="truncate text-sm">{account.address}</p>
                    <p className="mt-0.5 font-mono text-xs text-muted-foreground">
                      {describeServer(account)} ·{" "}
                      {account.tls === "implicit" ? "SSL/TLS" : "STARTTLS"} · {account.mailbox}
                    </p>
                    <p className="mt-0.5 font-mono text-xs text-muted-foreground">
                      最近同步：{formatDate(account.lastSyncedAt)}
                    </p>
                    {account.lastError ? (
                      <p className="mt-1 text-xs leading-5 text-destructive">{account.lastError}</p>
                    ) : null}
                  </div>
                  <div className="flex flex-wrap items-center gap-1">
                    {emailConfirmId === account.id ? (
                      <>
                        <Button
                          variant="destructive"
                          size="sm"
                          disabled={emailBusy}
                          onClick={() => void removeEmailAccount(account)}
                        >
                          确认删除
                        </Button>
                        <Button
                          variant="ghost"
                          size="sm"
                          disabled={emailBusy}
                          onClick={() => setEmailConfirmId(null)}
                        >
                          取消
                        </Button>
                      </>
                    ) : (
                      <>
                        <Button
                          variant="ghost"
                          size="sm"
                          disabled={emailBusy}
                          onClick={() => openEditEmail(account)}
                        >
                          编辑
                        </Button>
                        <Button
                          variant="destructive"
                          size="sm"
                          disabled={emailBusy}
                          onClick={() => {
                            setEmailConfirmId(account.id);
                            setEmailMessage(null);
                          }}
                        >
                          删除
                        </Button>
                      </>
                    )}
                  </div>
                </div>
              </div>
            ))}
          </div>
        )}

        {!canAddAccount(accounts) ? (
          <p className="mt-2 text-xs leading-5 text-warning">
            最多 {MAX_EMAIL_ACCOUNTS} 个账户，删除一个后再添加
          </p>
        ) : null}

        {accounts.length > 0 && !emailFormOpen ? (
          <div className="mt-3">
            <Button
              variant="outline"
              size="sm"
              disabled={emailBusy || !canAddAccount(accounts)}
              onClick={openAddEmail}
            >
              添加账户
            </Button>
          </div>
        ) : null}

        {emailFormOpen || accounts.length === 0 ? (
          <form
            className="mt-3 space-y-2 border-t border-border pt-3"
            onSubmit={submitEmailAccount}
          >
            <div className="flex flex-wrap items-baseline justify-between gap-2">
              <p className="text-xs font-medium text-muted-foreground">
                {emailEditingId ? "编辑账户" : "添加账户"}
              </p>
              <span className="font-mono text-xs text-muted-foreground">
                已配置 {accounts.length} / {MAX_EMAIL_ACCOUNTS}
              </span>
            </div>
            <div className="grid gap-2 sm:grid-cols-2">
              <label className="flex flex-col gap-1">
                <span className="text-xs text-muted-foreground">邮箱地址</span>
                <Input
                  type="email"
                  value={emailForm.address}
                  onChange={(event) => updateEmailAddress(event.target.value)}
                  placeholder="you@qq.com"
                  maxLength={320}
                  autoComplete="username"
                  disabled={emailBusy || emailEditingId !== null}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-xs text-muted-foreground">授权码 / 应用专用密码</span>
                <Input
                  type="password"
                  value={emailForm.password}
                  onChange={(event) =>
                    setEmailForm((current) => ({ ...current, password: event.target.value }))
                  }
                  placeholder={emailEditingId ? "留空表示不修改" : "QQ / 163 需使用授权码"}
                  maxLength={512}
                  autoComplete="new-password"
                  disabled={emailBusy}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-xs text-muted-foreground">服务器</span>
                <Input
                  value={emailForm.host}
                  onChange={(event) => {
                    emailHostTouched.current = true;
                    setEmailForm((current) => ({ ...current, host: event.target.value }));
                  }}
                  placeholder="imap.qq.com"
                  maxLength={253}
                  disabled={emailBusy || emailEditingId !== null}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-xs text-muted-foreground">端口</span>
                <Input
                  inputMode="numeric"
                  value={emailForm.port}
                  onChange={(event) =>
                    setEmailForm((current) => ({
                      ...current,
                      port: event.target.value.replace(/\D/g, "").slice(0, 5),
                    }))
                  }
                  placeholder={String(defaultPort(emailForm.tls))}
                  disabled={emailBusy}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-xs text-muted-foreground">加密方式</span>
                <select
                  className="h-8 w-full rounded-lg border border-input bg-transparent px-2.5 text-sm text-foreground outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50"
                  value={emailForm.tls}
                  onChange={(event) => updateEmailTls(event.target.value as EmailTls)}
                  disabled={emailBusy}
                >
                  <option value="implicit">SSL / TLS</option>
                  <option value="starttls">STARTTLS</option>
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-xs text-muted-foreground">文件夹</span>
                <Input
                  value={emailForm.mailbox}
                  onChange={(event) =>
                    setEmailForm((current) => ({ ...current, mailbox: event.target.value }))
                  }
                  placeholder="INBOX"
                  maxLength={128}
                  disabled={emailBusy}
                />
              </label>
            </div>
            <p className="text-xs leading-5 text-muted-foreground">
              QQ、163 与 Gmail 必须使用授权码或应用专用密码，不能填登录密码；Outlook / Microsoft 365
              已关闭基本认证，暂不支持。
            </p>
            <div className="flex flex-wrap items-center gap-2">
              <Button type="submit" disabled={emailBusy || !emailSubmittable}>
                {emailEditingId ? "保存修改" : "保存账户"}
              </Button>
              <Button
                variant="outline"
                disabled={emailBusy || !emailSubmittable}
                onClick={() => void testEmail()}
              >
                测试连接
              </Button>
              {accounts.length > 0 ? (
                <Button variant="ghost" disabled={emailBusy} onClick={closeEmailForm}>
                  取消
                </Button>
              ) : null}
            </div>
            {emailMessage ? (
              <p
                className={cn(
                  "font-mono text-xs leading-5 break-words",
                  emailFailed ? "text-destructive" : "text-success",
                )}
                role={emailFailed ? "alert" : "status"}
              >
                {emailMessage}
              </p>
            ) : null}
          </form>
        ) : emailMessage ? (
          <p
            className={cn(
              "mt-2 font-mono text-xs leading-5 break-words",
              emailFailed ? "text-destructive" : "text-success",
            )}
            role={emailFailed ? "alert" : "status"}
          >
            {emailMessage}
          </p>
        ) : null}
      </Section>

      <Section
        title="已读同步"
        description="标为已读会同步给 GitHub 通知和网页邮箱"
        action={
          readBack.blocked > 0 ? (
            <Button
              variant="outline"
              size="sm"
              disabled={readBackBusy}
              onClick={() => void retryReadBack()}
            >
              重试
            </Button>
          ) : null
        }
      >
        {readBack.pending === 0 && readBack.blocked === 0 ? (
          <p className="text-sm text-muted-foreground">都已同步。</p>
        ) : (
          <div className="space-y-1">
            <p className="font-mono text-xs">
              待同步 {readBack.pending} 条 · 需要重新授权 {readBack.blocked} 条
            </p>
            {readBack.lastError ? (
              <p className="text-xs leading-5 text-destructive">{readBack.lastError}</p>
            ) : null}
          </div>
        )}
      </Section>
    </>
  );
}

export default EmailAccountsSection;
