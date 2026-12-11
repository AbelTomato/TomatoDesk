import { useState } from "react";

import { Button, cn } from "../../../components/ui";
import { exportCapturesJson, exportCapturesMarkdown, type AppInfo } from "../../../lib/api";
import Section from "../Section";

/** 本地数据导出与「关于」。两者都是只读信息，放一起不打断上面的配置流程。 */
function DataSection({ info }: { info: AppInfo | null }) {
  const [exporting, setExporting] = useState(false);
  const [exportMessage, setExportMessage] = useState<string | null>(null);
  const [exportFailed, setExportFailed] = useState(false);

  async function exportData(format: "json" | "markdown") {
    if (exporting) return;
    setExporting(true);
    setExportMessage(null);
    setExportFailed(false);
    try {
      const result =
        format === "json" ? await exportCapturesJson() : await exportCapturesMarkdown();
      if (result) setExportMessage(`已导出 ${result.captureCount} 条随记。`);
    } catch (exportError) {
      setExportFailed(true);
      setExportMessage(exportError instanceof Error ? exportError.message : "导出失败，请重试。");
    } finally {
      setExporting(false);
    }
  }

  return (
    <>
      <Section title="本地数据" description="导出的文件包含全部个人条目、标签与仓库列表">
        <div className="flex flex-wrap gap-2">
          <Button variant="outline" disabled={exporting} onClick={() => void exportData("json")}>
            导出 JSON
          </Button>
          <Button
            variant="outline"
            disabled={exporting}
            onClick={() => void exportData("markdown")}
          >
            导出 Markdown
          </Button>
        </div>
        {exportMessage ? (
          <p
            className={cn(
              "mt-2 font-mono text-xs leading-5 break-words",
              exportFailed ? "text-destructive" : "text-success",
            )}
            role={exportFailed ? "alert" : "status"}
          >
            {exportMessage}
          </p>
        ) : null}
      </Section>

      <Section title="关于">
        <p className="font-mono text-xs text-muted-foreground">
          {info ? `${info.name} ${info.version} · ${info.environment}` : "—"}
        </p>
      </Section>
    </>
  );
}

export default DataSection;
