/**
 * 按域拆开的 IPC 层，统一从这里重导出。
 *
 * 调用方仍然写 `import { … } from "../../lib/api"`：模块路径从 `api.ts` 变成
 * `api/index.ts`，解析结果不变，所以这次拆分不需要动任何调用方。
 */

export * from "./client";
export * from "./app";
export * from "./captures";
export * from "./tags";
export * from "./tasks";
export * from "./inbox";
export * from "./email";
export * from "./repos";
export * from "./agent";
export * from "./approvals";
export * from "./digest";
