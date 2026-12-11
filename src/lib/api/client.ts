/**
 * IPC 底座：把一次 `invoke` 变成 `Promise<T>` 或 `ApiError`，并留一个只读的预览开关。
 *
 * 按域拆分的模块都只依赖这里，不互相 import `call`——否则一个域改了签名，其余域
 * 全要跟着改。类型与命令的形状留在各自的域文件里。
 */

import { invoke } from "@tauri-apps/api/core";

import { retryWhileBooting } from "../backendBoot";

export type CommandErrorCode = "validation" | "not_found" | "conflict" | "internal";

export interface CommandErrorPayload {
  code: CommandErrorCode;
  message: string;
}

export class ApiError extends Error {
  constructor(
    readonly code: CommandErrorCode,
    message: string,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

const commandErrorCodes: CommandErrorCode[] = ["validation", "not_found", "conflict", "internal"];

function normalizeError(error: unknown): ApiError {
  if (typeof error === "object" && error !== null) {
    const candidate = error as Partial<CommandErrorPayload>;
    if (
      typeof candidate.message === "string" &&
      candidate.code !== undefined &&
      commandErrorCodes.includes(candidate.code)
    ) {
      return new ApiError(candidate.code, candidate.message);
    }
  }

  return new ApiError("internal", typeof error === "string" ? error : "IPC request failed");
}

export async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await retryWhileBooting(() => (args ? invoke<T>(command, args) : invoke<T>(command)));
  } catch (error) {
    throw normalizeError(error);
  }
}

/**
 * 开发模式下的界面走查开关：带 `?preview` 时读接口返回 fixtures。
 * 生产构建里 `import.meta.env.DEV` 为 false，这段连同 fixtures 一起被摇掉。
 */
export const previewMode =
  import.meta.env.DEV && new URLSearchParams(window.location.search).has("preview");

type Fixtures = (typeof import("../../features/dev/fixtures"))["fixtures"];

export async function preview<T>(pick: (data: Fixtures) => T): Promise<T | null> {
  if (!previewMode) return null;
  const { fixtures } = await import("../../features/dev/fixtures");
  return pick(fixtures);
}
