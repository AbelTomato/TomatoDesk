/**
 * 启动竞态的兜底：窗口是在 Tauri 的 `setup` 之前创建的，所以前端挂载、发出
 * 第一批查询时，Rust 那边可能还没跑到 `.manage(database)`。这时 Tauri 回的是
 * `state not managed for field ...`，界面上就是一张错误卡片，点「重新加载」才好。
 *
 * 空库首次启动尤其明显：要跑完十几个迁移，界面早就在发查询了。真实机器上
 * 全新安装的第一次启动就是这么撞上的（见 `docs/development-logs/2026-12-08.md`）。
 *
 * 只重试这一种错误。数据库锁住、命令不存在、参数不对，都该立刻报给用户。
 */

/** 8 秒预算：盖得住空库迁移，又不会让真正的故障看起来像卡死。 */
export const BACKEND_BOOT_ATTEMPTS = 40;
export const BACKEND_BOOT_DELAY_MS = 200;

export function isBackendNotReady(error: unknown): boolean {
  const message =
    typeof error === "string" ? error : ((error as { message?: string } | null)?.message ?? "");
  return message.includes("state not managed");
}

export interface RetryOptions {
  attempts?: number;
  delayMs?: number;
  /** 测试里换成立即返回，免得真的等 8 秒。 */
  sleep?: (ms: number) => Promise<void>;
}

const defaultSleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

export async function retryWhileBooting<T>(
  run: () => Promise<T>,
  options: RetryOptions = {},
): Promise<T> {
  const attempts = options.attempts ?? BACKEND_BOOT_ATTEMPTS;
  const delayMs = options.delayMs ?? BACKEND_BOOT_DELAY_MS;
  const sleep = options.sleep ?? defaultSleep;

  for (let attempt = 1; ; attempt += 1) {
    try {
      return await run();
    } catch (error) {
      if (attempt >= attempts || !isBackendNotReady(error)) {
        throw error;
      }
      await sleep(delayMs);
    }
  }
}
