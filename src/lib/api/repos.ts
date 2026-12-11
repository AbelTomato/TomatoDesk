/**
 * 仓库：GitHub 仓库与令牌、同步、PR / Issue 对话、Release。
 */

import { call, preview } from "./client";

export interface GithubRepo {
  id: string;
  owner: string;
  name: string;
  enabled: boolean;
  lastSyncedAt: string | null;
  etag: string | null;
  description: string | null;
  homepage: string | null;
  language: string | null;
  stars: number | null;
  forks: number | null;
  openIssues: number | null;
  defaultBranch: string | null;
  pushedAt: string | null;
  isArchived: boolean;
  isPrivate: boolean;
  /** README 原文，只在仓库概览里按需展示。 */
  readmeText: string | null;
  readmeSummary: string | null;
  readmeSyncedAt: string | null;
  customDescription: string | null;
  customNote: string | null;
  metaSyncedAt: string | null;
  createdAt: string;
  updatedAt: string;
}

export type ThreadKind = "pull_request" | "issue";
export type ThreadState = "open" | "draft" | "merged" | "closed";
export type ThreadRelationship = "author" | "assigned" | "review_requested" | "reviewed" | "none";

export interface ThreadSummary {
  id: string;
  repoId: string;
  kind: ThreadKind;
  number: number;
  title: string;
  state: ThreadState;
  author: string | null;
  url: string;
  summary: string | null;
  isAuthor: boolean;
  isAssigned: boolean;
  reviewRequested: boolean;
  reviewed: boolean;
  commentCount: number;
  additions: number | null;
  deletions: number | null;
  changedFiles: number | null;
  createdAt: string;
  updatedAt: string;
  closedAt: string | null;
  mergedAt: string | null;
}

export interface ThreadDetail extends ThreadSummary {
  body: string | null;
  /** 本地缓存的评论；打开详情时先渲染它，再按需刷新。 */
  comments: ThreadComment[];
  commentsSyncedAt: string | null;
}

/** 一条对话评论（PR 与 Issue 共用）。 */
export interface ThreadComment {
  id: string;
  threadId: string;
  githubId: number;
  author: string | null;
  body: string;
  url: string;
  createdAt: string;
  updatedAt: string;
  syncedAt: string;
}

/** 刷新结果：拉取失败时退回缓存，`stale` 为 true 并带错误说明。 */
export interface ThreadComments {
  comments: ThreadComment[];
  syncedAt: string | null;
  stale: boolean;
  error: string | null;
}

export interface ThreadPage {
  threads: ThreadSummary[];
  nextCursor: string | null;
  hasMore: boolean;
}

export interface ThreadPageInput {
  repoId: string;
  kind?: ThreadKind | null;
  state?: ThreadState | null;
  relationship?: ThreadRelationship | null;
  cursor?: string | null;
  limit?: number;
}

export interface RepoThreadCounts {
  openPullRequests: number;
  openIssues: number;
  reviews: number;
  releases: number;
  captures: number;
}

export interface RepoSummary {
  id: string;
  owner: string;
  name: string;
  /** 展示用描述：自定义优先。 */
  description: string | null;
  language: string | null;
  stars: number | null;
  openPullRequests: number;
  openIssues: number;
  reviews: number;
  releases: number;
  captures: number;
  enabled: boolean;
  lastSyncedAt: string | null;
  isArchived: boolean;
  isPrivate: boolean;
}

export interface RepoDetail extends GithubRepo {
  counts: RepoThreadCounts;
}

export interface GithubRelease {
  id: string;
  repoId: string;
  tagName: string;
  name: string | null;
  url: string;
  body: string | null;
  summary: string | null;
  isDraft: boolean;
  isPrerelease: boolean;
  publishedAt: string | null;
  createdAt: string;
  syncedAt: string;
}

export interface GithubSyncRun {
  id: string;
  source: string;
  startedAt: string;
  finishedAt: string | null;
  status: "running" | "succeeded" | "failed";
  error: string | null;
}

export interface GithubSyncSummary {
  repoId: string;
  threadsCount: number;
  releasesCount: number;
  /** 新增或内容变化的行数，0 即没有变化。 */
  changedCount: number;
  notModified: boolean;
  syncedAt: string;
}

export interface GithubTokenStatus {
  configured: boolean;
}

export function addGithubRepo(url: string): Promise<GithubRepo> {
  return call("add_github_repo", { input: { url } });
}

export async function listGithubRepos(): Promise<GithubRepo[]> {
  const mocked = await preview((data) => data.githubRepos);
  return mocked ?? call("list_github_repos");
}

export function removeGithubRepo(id: string): Promise<void> {
  return call("remove_github_repo", { input: { id } });
}

export async function getGithubTokenStatus(): Promise<GithubTokenStatus> {
  const mocked = await preview(() => ({ configured: true }));
  return mocked ?? call("get_github_token_status");
}

export function saveGithubToken(token: string): Promise<GithubTokenStatus> {
  return call("save_github_token", { input: { token } });
}

export function deleteGithubToken(): Promise<GithubTokenStatus> {
  return call("delete_github_token");
}

export type GithubSyncScope = "incremental" | "full";

/** `full` 是显式的「加载历史」：拉全部状态并忽略增量游标。 */
export function syncGithubRepo(
  id: string,
  scope: GithubSyncScope = "incremental",
): Promise<GithubSyncSummary> {
  return call("sync_github_repo", { input: { id, scope } });
}

export function syncAllGithubRepos(): Promise<GithubSyncSummary[]> {
  return call("sync_all_github_repos");
}

export async function listGithubSyncRuns(): Promise<GithubSyncRun[]> {
  const mocked = await preview((data) => data.syncRuns);
  return mocked ?? call("list_github_sync_runs");
}

export async function listRepos(): Promise<RepoSummary[]> {
  const mocked = await preview((data) => data.repos);
  return mocked ?? call("list_repos");
}

export async function getRepo(id: string): Promise<RepoDetail> {
  const mocked = await preview((data) => data.repo);
  return mocked ?? call("get_repo", { input: { id } });
}

/** 自定义描述与备注；传空字符串表示清除。 */
export function updateRepoMeta(input: {
  id: string;
  customDescription: string | null;
  customNote: string | null;
}): Promise<RepoDetail> {
  return call("update_repo_meta", { input });
}

export async function listRepoThreads(input: ThreadPageInput): Promise<ThreadPage> {
  const mocked = await preview((data) => data.threadsFor(input));
  return mocked ?? call("list_repo_threads", { input });
}

export async function getThread(id: string): Promise<ThreadDetail> {
  const mocked = await preview((data) => data.detailFor(id));
  return mocked ?? call("get_thread", { input: { id } });
}

/** 评论按需拉取：本地够新时后端直接返回缓存，`force` 用于手动刷新。 */
export async function refreshThreadComments(id: string, force = false): Promise<ThreadComments> {
  const mocked = await preview((data) => data.commentsFor(id));
  return mocked ?? call("refresh_thread_comments", { input: { id, force } });
}

export async function listRepoReleases(repoId: string): Promise<GithubRelease[]> {
  const mocked = await preview((data) => data.releases);
  return mocked ?? call("list_repo_releases", { input: { id: repoId } });
}
