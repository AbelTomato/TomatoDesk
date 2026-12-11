import { useState } from "react";

import { Button, Input, cn } from "../../../components/ui";
import { openSiteLogin } from "../../../lib/api";
import Section from "../Section";

/** 登录站点只建立会话，不绑定随手记；成功后窗口自己留在前台等用户操作。 */
function SiteLoginSection() {
  const [loginSite, setLoginSite] = useState("");
  const [loginBusy, setLoginBusy] = useState(false);
  const [loginMessage, setLoginMessage] = useState<string | null>(null);
  const [loginFailed, setLoginFailed] = useState(false);

  async function submitSiteLogin(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!loginSite.trim() || loginBusy) return;
    setLoginBusy(true);
    setLoginMessage(null);
    try {
      await openSiteLogin(loginSite.trim());
      setLoginFailed(false);
      setLoginMessage("登录窗口已打开，登录完成后关掉窗口即可；之后保存的链接会复用这次会话。");
    } catch (loginError) {
      setLoginFailed(true);
      setLoginMessage(loginError instanceof Error ? loginError.message : "打开登录窗口失败。");
    } finally {
      setLoginBusy(false);
    }
  }

  return (
    <Section
      title="网页抓取"
      description="抓取需要登录的站点（知乎、公众号等）之前，先在这里登录一次"
    >
      <form className="flex flex-col gap-2 sm:flex-row" onSubmit={submitSiteLogin}>
        <Input
          className="flex-1"
          type="text"
          value={loginSite}
          onChange={(event) => setLoginSite(event.target.value)}
          placeholder="zhihu.com 或 https://www.zhihu.com"
          maxLength={4096}
        />
        <Button type="submit" disabled={loginBusy || !loginSite.trim()}>
          {loginBusy ? "打开中…" : "打开登录窗口"}
        </Button>
      </form>
      {loginMessage ? (
        <p
          className={cn(
            "mt-2 font-mono text-xs leading-5 break-words",
            loginFailed ? "text-destructive" : "text-success",
          )}
          role={loginFailed ? "alert" : "status"}
        >
          {loginMessage}
        </p>
      ) : (
        <p className="mt-2 text-xs leading-5 text-muted-foreground">
          登录状态不写进数据库；想换账号需要手动清除数据目录下的 browser-profile。
        </p>
      )}
    </Section>
  );
}

export default SiteLoginSection;
