/**
 * 待办：四个状态的流转，以及它从收件箱带过来的来源字段。
 */

import { call, preview } from "./client";
import type { InboxSourceKind } from "./inbox";

export type TaskStatus = "open" | "done" | "cancelled";

/** 待办字段都是短文本，列表与详情共用同一个投影，没有单列 summary 类型。 */
export interface Task {
  id: string;
  title: string;
  note: string | null;
  status: TaskStatus;
  /** `manual` / `inbox` / `capture`；手动创建为 `manual`。 */
  originKind: string | null;
  originId: string | null;
  /** 来源消息的消息源类型；列表行据此把「来自收件箱」写细，非收件箱来源为空。 */
  originSourceKind: InboxSourceKind | null;
  createdAt: string;
  updatedAt: string;
  /** 完成时间；取消或重开会清空。 */
  completedAt: string | null;
}

export interface TaskPage {
  tasks: Task[];
  nextCursor: string | null;
  hasMore: boolean;
}

export interface TaskPageInput {
  /** undefined / null 表示全部。 */
  status?: TaskStatus | null;
  cursor?: string | null;
  limit?: number;
}

export interface TaskCounts {
  open: number;
  done: number;
  cancelled: number;
  all: number;
}

export interface CreateTaskInput {
  title: string;
  note?: string | null;
}

export interface UpdateTaskInput {
  id: string;
  title: string;
  note: string | null;
}

export async function createTask(input: CreateTaskInput): Promise<Task> {
  const mocked = await preview((data) => data.createTask(input));
  return mocked ?? call("create_task", { input });
}

export async function listTasksPage(input: TaskPageInput): Promise<TaskPage> {
  const mocked = await preview((data) => data.tasksPage(input));
  return mocked ?? call("list_tasks_page", { input });
}

export async function countTasks(): Promise<TaskCounts> {
  const mocked = await preview((data) => data.taskCounts());
  return mocked ?? call("count_tasks");
}

export async function updateTask(input: UpdateTaskInput): Promise<Task> {
  const mocked = await preview((data) => data.updateTask(input));
  return mocked ?? call("update_task", { input });
}

export async function completeTask(id: string): Promise<Task> {
  const mocked = await preview((data) => data.setTaskStatus(id, "done"));
  return mocked ?? call("complete_task", { input: { id } });
}

export async function cancelTask(id: string): Promise<Task> {
  const mocked = await preview((data) => data.setTaskStatus(id, "cancelled"));
  return mocked ?? call("cancel_task", { input: { id } });
}

export async function reopenTask(id: string): Promise<Task> {
  const mocked = await preview((data) => data.setTaskStatus(id, "open"));
  return mocked ?? call("reopen_task", { input: { id } });
}
