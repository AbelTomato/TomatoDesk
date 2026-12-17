/**
 * 朝闻夕拾：每日简报、信源配置与生成状态。
 *
 * 字段名与 Rust 侧 `domain::digest` 的 camelCase 序列化一一对应。
 */

import { call } from "./client";

export type DigestDomain = "politics" | "tech";
export type DigestLayer = "core" | "opinion" | "primary" | "supplement";
export type DigestStatus = "running" | "success" | "failed";
export type DigestSourceRunStatus = "ok" | "failed";

export interface DigestSettings {
  enabled: boolean;
  /** `HH:MM` 本地时间。 */
  scheduleTime: string;
  preferences: string;
  /** 为空表示跟随网关返回的第一个可用模型。 */
  model: string | null;
}

export interface DigestSource {
  id: string;
  name: string;
  domain: DigestDomain;
  layer: DigestLayer;
  adapter: string;
  url: string;
  enabled: boolean;
  maxItems: number;
  weight: number;
  options: Record<string, unknown>;
  builtin: boolean;
}

export interface Digest {
  date: string;
  status: DigestStatus;
  contentMd: string | null;
  model: string | null;
  error: string | null;
  attempt: number;
  startedAt: string;
  finishedAt: string | null;
}

/** 历史列表用的投影，不带正文。 */
export interface DigestSummary {
  date: string;
  status: DigestStatus;
  error: string | null;
  attempt: number;
  startedAt: string;
  finishedAt: string | null;
}

export interface DigestItem {
  id: number;
  digestDate: string;
  sourceId: string;
  domain: DigestDomain;
  layer: DigestLayer;
  title: string;
  url: string;
  summary: string | null;
  publishedAt: string | null;
  heat: string | null;
  clusterKey: string | null;
}

export interface DigestSourceRun {
  sourceId: string;
  status: DigestSourceRunStatus;
  itemCount: number;
  durationMs: number;
  error: string | null;
}

export interface DigestDetail {
  digest: Digest | null;
  items: DigestItem[];
  sourceRuns: DigestSourceRun[];
}

/** 保存信源的输入。内置源的适配器由后端维护，前端不回传 `builtin`。 */
export interface SaveDigestSourceInput {
  id?: string;
  name: string;
  domain: DigestDomain;
  layer: DigestLayer;
  adapter: string;
  url: string;
  enabled: boolean;
  maxItems?: number;
  weight?: number;
  options?: Record<string, unknown>;
}

/** Tauri 事件名：调度器或手动生成结束后发出。 */
export const DIGEST_UPDATED_EVENT = "digest-updated";

export function getDigestSettings(): Promise<DigestSettings> {
  return call("get_digest_settings");
}

export function saveDigestSettings(settings: DigestSettings): Promise<DigestSettings> {
  return call("save_digest_settings", { input: settings });
}

export function listDigests(limit?: number): Promise<DigestSummary[]> {
  return call("list_digests", { input: { limit: limit ?? null } });
}

export function getDigestDetail(date: string): Promise<DigestDetail> {
  return call("get_digest_detail", { input: { date } });
}

/** 立即生成今天的简报；正在生成时后端会拒绝。 */
export function generateDigestNow(): Promise<Digest> {
  return call("generate_digest_now");
}

export function listDigestSources(): Promise<DigestSource[]> {
  return call("list_digest_sources");
}

export function saveDigestSource(input: SaveDigestSourceInput): Promise<DigestSource> {
  return call("save_digest_source", { input });
}

export function deleteDigestSource(id: string): Promise<boolean> {
  return call("delete_digest_source", { input: { id } });
}
