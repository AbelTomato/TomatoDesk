import { useState } from "react";

import { SectionTitle } from "../../../components/ui";
import type { RepoDetail as RepoDetailData } from "../../../lib/api";
import { formatCount, formatRelative } from "../../../lib/format";
import { openExternal } from "../../../lib/openExternal";
import InlineEdit from "./InlineEdit";

function OverviewTab({
  repo,
  onSaveMeta,
}: {
  repo: RepoDetailData;
  onSaveMeta: (description: string, note: string) => Promise<void>;
}) {
  const [showReadme, setShowReadme] = useState(false);
  const homepage = repo.homepage;

  return (
    <div className="grid gap-8 px-5 py-6 sm:px-7 lg:grid-cols-[minmax(0,1.6fr)_minmax(15rem,1fr)]">
      <div className="space-y-7">
        <section>
          <SectionTitle>描述</SectionTitle>
          <p className="mt-2 text-sm leading-7 whitespace-pre-wrap">
            {repo.description ?? "仓库没有填写描述。"}
          </p>
        </section>

        <section>
          <div className="flex items-baseline justify-between gap-3 border-b border-border pb-2">
            <h3 className="text-sm font-bold tracking-tight">README 摘要</h3>
            {repo.readmeText ? (
              <button
                className="font-mono text-xs text-link hover:underline"
                type="button"
                onClick={() => setShowReadme((current) => !current)}
              >
                {showReadme ? "收起原文" : "查看原文"}
              </button>
            ) : null}
          </div>
          {repo.readmeSummary ? (
            <p className="mt-2 text-sm leading-7">{repo.readmeSummary}</p>
          ) : (
            <p className="mt-2 text-sm text-muted-foreground">
              还没有 README 摘要，同步后会从 README 生成纯文本摘要。
            </p>
          )}
          {showReadme && repo.readmeText ? (
            <pre className="mt-3 max-h-96 overflow-auto rounded-lg bg-background p-3 font-mono text-xs leading-6 whitespace-pre-wrap text-muted-foreground">
              {repo.readmeText}
            </pre>
          ) : null}
        </section>

        <section>
          <SectionTitle>自定义描述</SectionTitle>
          <p className="mt-1 text-xs text-muted-foreground">
            失焦保存，留空则回到仓库自带的 description。
          </p>
          <div className="mt-2">
            <InlineEdit
              value={repo.customDescription}
              placeholder="给自己写一句这个仓库的定位"
              onSave={(next) => onSaveMeta(next, repo.customNote ?? "")}
            />
          </div>
        </section>

        <section>
          <SectionTitle>备注</SectionTitle>
          <div className="mt-2">
            <InlineEdit
              value={repo.customNote}
              placeholder="记录约定、分支策略、发布节奏…"
              multiline
              onSave={(next) => onSaveMeta(repo.customDescription ?? "", next)}
            />
          </div>
        </section>
      </div>

      <aside className="space-y-6">
        <section>
          <SectionTitle>仓库信息</SectionTitle>
          <dl className="divide-y divide-border text-sm">
            {[
              ["语言", repo.language ?? "—"],
              ["Stars", formatCount(repo.stars)],
              ["Forks", formatCount(repo.forks)],
              ["Open issues", formatCount(repo.openIssues)],
              ["默认分支", repo.defaultBranch ?? "—"],
              ["最近推送", formatRelative(repo.pushedAt)],
              ["最近同步", formatRelative(repo.metaSyncedAt)],
            ].map(([label, value]) => (
              <div key={label} className="flex items-baseline justify-between gap-3 py-1.5">
                <dt className="text-muted-foreground">{label}</dt>
                <dd className="font-mono text-xs">{value}</dd>
              </div>
            ))}
          </dl>
        </section>

        <section>
          <SectionTitle>进行中</SectionTitle>
          <dl className="divide-y divide-border text-sm">
            {[
              ["PR", repo.counts.openPullRequests],
              ["Issue", repo.counts.openIssues],
              ["评审", repo.counts.reviews],
              ["Release", repo.counts.releases],
              ["相关随记", repo.counts.captures],
            ].map(([label, value]) => (
              <div key={label} className="flex items-baseline justify-between gap-3 py-1.5">
                <dt className="text-muted-foreground">{label}</dt>
                <dd className="font-mono text-xs">{value}</dd>
              </div>
            ))}
          </dl>
        </section>

        {homepage ? (
          <button
            className="block w-full truncate text-left font-mono text-xs break-all text-link hover:underline"
            type="button"
            onClick={() => void openExternal(homepage)}
          >
            {homepage}
          </button>
        ) : null}
      </aside>
    </div>
  );
}

export default OverviewTab;
