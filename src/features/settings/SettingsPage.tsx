import { useEffect, useState } from "react";

import { useToolbarSlot } from "../../app/useToolbar";
import { getAppInfo, type AppInfo } from "../../lib/api";
import AgentRuntimeSection from "./AgentRuntimeSection";
import AgentSection from "./AgentSection";
import InboxRulesSection from "./InboxRulesSection";
import DataSection from "./sections/DataSection";
import EmailAccountsSection from "./sections/EmailAccountsSection";
import GithubTokenSection from "./sections/GithubTokenSection";
import SiteLoginSection from "./sections/SiteLoginSection";
import WatchedReposSection from "./sections/WatchedReposSection";
import { useSettingsData } from "./useSettingsData";

/**
 * 设置页外壳。
 *
 * 只做三件事：拉共享数据、放全局提示条、按顺序摆区块。每个区块自己管输入框、
 * 自己渲染消息，所以「保存 Token 中」不会再让「同步全部」一起变灰。
 */
function SettingsPage() {
  const data = useSettingsData();
  const [info, setInfo] = useState<AppInfo | null>(null);

  useEffect(() => {
    void getAppInfo()
      .then(setInfo)
      .catch(() => setInfo(null));
  }, []);

  useToolbarSlot({
    title: "设置",
    meta: info ? `${info.name} ${info.version} · ${info.environment}` : "—",
  });

  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <header className="border-b border-border px-5 py-3 sm:px-7">
        <p className="text-sm text-muted-foreground">设置</p>
      </header>

      <div className="px-5 py-5 sm:px-7">
        <div className="max-w-3xl">
          {data.error ? (
            <p className="callout callout-error px-3 py-2 text-sm text-destructive">{data.error}</p>
          ) : null}
          {data.notice ? (
            <p className="callout callout-success px-3 py-2 text-sm text-success">{data.notice}</p>
          ) : null}

          <div className="divide-y divide-border">
            <GithubTokenSection
              runs={data.runs}
              tokenConfigured={data.tokenConfigured}
              onTokenConfigured={data.setTokenConfigured}
              onError={data.setError}
              onNotice={data.setNotice}
            />

            <EmailAccountsSection
              accounts={data.accounts}
              onAccounts={data.setAccounts}
              readBack={data.readBack}
              onReadBack={data.setReadBack}
              onReload={data.reload}
              onError={data.setError}
              onNotice={data.setNotice}
            />

            <InboxRulesSection />

            <AgentSection />

            <AgentRuntimeSection />

            <WatchedReposSection
              repos={data.repos}
              tokenConfigured={data.tokenConfigured}
              onReload={data.reload}
              onError={data.setError}
              onNotice={data.setNotice}
            />

            <SiteLoginSection />

            <DataSection info={info} />
          </div>
        </div>
      </div>
    </div>
  );
}

export default SettingsPage;
