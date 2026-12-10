import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

/**
 * 合并类名：`clsx` 负责条件拼接，`twMerge` 负责消解同属性冲突。
 *
 * 与旧的纯拼接相比，后写的工具类会真正覆盖先写的同类（`px-2` + `px-4` → `px-4`），
 * 因此组件的 `className` 可以放心覆盖内置样式，不必再靠「不要覆盖同属性」的约定维持。
 * 自定义 CSS 类（如 `.callout`）不在 Tailwind 工具类表里，twMerge 不认识，仍按原样拼接。
 */
export function cn(...values: ClassValue[]): string {
  return twMerge(clsx(values));
}
