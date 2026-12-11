import { useEffect, useState } from "react";

import { Badge, cn } from "../../../components/ui";
import { listRepoReleases, type GithubRelease } from "../../../lib/api";
import { formatDate } from "../../../lib/format";
import { openExternal } from "../../../lib/openExternal";

function ReleasesTab({ repoId }: { repoId: string }) {
  const [releases, setReleases] = useState<GithubRelease[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);

  useEffect(() => {
    let disposed = false;
    setLoading(true);
    void listRepoReleases(repoId)
      .then((value) => {
        if (!disposed) setReleases(value);
      })
      .catch((loadError) => {
        if (!disposed) {
          setError(loadError instanceof Error ? loadError.message : "加载 Release 失败。");
        }
      })
      .finally(() => {
        if (!disposed) setLoading(false);
      });
    return () => {
      disposed = true;
    };
  }, [repoId]);

  if (loading) {
    return <p className="px-5 py-6 font-mono text-xs text-muted-foreground sm:px-7">正在加载…</p>;
  }
  if (error) {
    return <p className="px-5 py-6 text-sm text-destructive sm:px-7">{error}</p>;
  }
  if (releases.length === 0) {
    return (
      <p className="px-5 py-6 text-sm text-muted-foreground sm:px-7">
        这个仓库还没有 Release，同步后会出现在这里。
      </p>
    );
  }

  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="divide-y divide-border">
        {releases.map((release) => (
          <article key={release.id} className="px-5 py-4 sm:px-7">
            <div className="flex flex-wrap items-baseline gap-2">
              <span className="font-mono text-sm text-link">{release.tagName}</span>
              {release.name ? <span className="text-sm font-medium">{release.name}</span> : null}
              {release.isPrerelease ? <Badge>pre-release</Badge> : null}
              {release.isDraft ? <Badge>draft</Badge> : null}
              <time className="ml-auto font-mono text-xs text-muted-foreground">
                {formatDate(release.publishedAt ?? release.createdAt)}
              </time>
            </div>
            {release.body ? (
              <>
                <p
                  className={cn(
                    "mt-2 text-sm leading-6 whitespace-pre-wrap text-muted-foreground",
                    expanded === release.id ? "" : "line-clamp-3",
                  )}
                >
                  {release.body}
                </p>
                <div className="mt-2 flex gap-3">
                  <button
                    className="font-mono text-xs text-link hover:underline"
                    type="button"
                    onClick={() =>
                      setExpanded((current) => (current === release.id ? null : release.id))
                    }
                  >
                    {expanded === release.id ? "收起" : "展开全文"}
                  </button>
                  <button
                    className="font-mono text-xs text-muted-foreground hover:text-foreground hover:underline"
                    type="button"
                    onClick={() => void openExternal(release.url)}
                  >
                    在 GitHub 打开
                  </button>
                </div>
              </>
            ) : null}
          </article>
        ))}
      </div>
    </div>
  );
}

export default ReleasesTab;
