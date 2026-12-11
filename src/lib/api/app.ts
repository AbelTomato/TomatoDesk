/**
 * 应用级接口：版本与环境、迁移提示、更新通知、本地数据导出。
 */

import { call, preview } from "./client";

export interface AppInfo {
  name: string;
  version: string;
  environment: "development" | "production";
}

/** 本次启动执行了数据库迁移时的提示，`migratedTo` 为空表示无需提示。 */
export interface MigrationNotice {
  migratedTo: number | null;
  backupPath: string | null;
  message: string | null;
}

export interface ExportResult {
  path: string;
  captureCount: number;
}

export async function getAppInfo(): Promise<AppInfo> {
  const mocked = await preview((data) => data.appInfo);
  return mocked ?? call("get_app_info");
}

export async function getMigrationNotice(): Promise<MigrationNotice> {
  const mocked = await preview((data) => data.migrationNotice);
  return mocked ?? call("get_migration_notice");
}

/** 主窗口不可见时用系统通知告知新版本；通知本身不支持点击跳转。 */
export function notifyUpdateAvailable(version: string): Promise<void> {
  return call<void>("notify_update_available", { version });
}

export function exportCapturesJson(): Promise<ExportResult | null> {
  return call("export_captures_json");
}

export function exportCapturesMarkdown(): Promise<ExportResult | null> {
  return call("export_captures_markdown");
}
