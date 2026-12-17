import { useEffect, useState } from "react";

import { cn, Row } from "../../components/ui";
import { useToolbarSlot } from "../../app/useToolbar";
import { getAppInfo, type AppInfo } from "../../lib/api";
import AgentRuntimeSection from "./AgentRuntimeSection";
import AgentSection from "./AgentSection";
import InboxRulesSection from "./InboxRulesSection";
import DataSection from "./sections/DataSection";
import DigestSettingsSection from "./sections/DigestSettingsSection";
import EmailAccountsSection from "./sections/EmailAccountsSection";
import GithubTokenSection from "./sections/GithubTokenSection";
import SiteLoginSection from "./sections/SiteLoginSection";
import WatchedReposSection from "./sections/WatchedReposSection";
import { settingsCategories, type SettingsCategory } from "./categories";
import { useSettingsData } from "./useSettingsData";

interface SettingsPageProps {
  category: SettingsCategory;
  onCategoryChange: (category: SettingsCategory) => void;
}

/**
 * 设置页外壳：左侧分类导航，右侧按分类摆区块。
 *
 * 每个区块自己管输入框、自己渲染消息，所以「保存 Token 中」不会让「同步全部」
 * 一起变灰。所有分类保持挂载、用 `hidden` 切换：来回切分类时未保存的草稿还在。
 */
function SettingsPage({ category, onCategoryChange }: SettingsPageProps) {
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

  const panelClass = (id: SettingsCategory) =>
    cn("divide-y divide-border", category !== id && "hidden");

  return (
    <div className="flex min-h-0 flex-1 flex-col lg:flex-row">
      <nav
        aria-label="设置分类"
        className="flex shrink-0 gap-1 overflow-x-auto border-b border-border px-3 py-2 lg:w-52 lg:flex-col lg:overflow-y-auto lg:border-r lg:border-b-0 lg:px-3 lg:py-4"
      >
        {settingsCategories.map((item) => (
          <Row
            key={item.id}
            active={item.id === category}
            aria-current={item.id === category ? "page" : undefined}
            className="shrink-0 lg:shrink"
            onClick={() => onCategoryChange(item.id)}
          >
            {item.label}
          </Row>
        ))}
      </nav>

      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="px-5 py-5 sm:px-7">
          <div className="max-w-3xl">
            {data.error ? (
              <p className="callout callout-error mb-3 px-3 py-2 text-sm text-destructive">
                {data.error}
              </p>
            ) : null}
            {data.notice ? (
              <p className="callout callout-success mb-3 px-3 py-2 text-sm text-success">
                {data.notice}
              </p>
            ) : null}

            <div className={panelClass("account")}>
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
              <SiteLoginSection />
            </div>

            <div className={panelClass("capture")}>
              <WatchedReposSection
                repos={data.repos}
                tokenConfigured={data.tokenConfigured}
                onReload={data.reload}
                onError={data.setError}
                onNotice={data.setNotice}
              />
              <InboxRulesSection />
            </div>

            <div className={panelClass("agent")}>
              <AgentSection />
              <AgentRuntimeSection />
            </div>

            <div className={panelClass("digest")}>
              <DigestSettingsSection />
            </div>

            <div className={panelClass("data")}>
              <DataSection info={info} />
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

export default SettingsPage;
