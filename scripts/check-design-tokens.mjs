#!/usr/bin/env node
// 设计规范落地检查：旧 token 清零、模糊只出现在浮层组件。
// 用法：pnpm check:design（在仓库根目录运行）。

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const SOURCE_DIR = "src";

/** 旧 token 与禁用写法，出现即视为未清理干净。 */
const forbidden = [
  { pattern: /tomato-/, note: "旧番茄色 token" },
  { pattern: /\bink-/, note: "旧 ink token" },
  { pattern: /bg-canvas|bg-surface|border-line/, note: "旧语义类名" },
  { pattern: /text-white/, note: "硬编码白色文字" },
  { pattern: /tracking-\[0\.18em\]/, note: "旧眉标字距" },
  {
    pattern: /\bbg-(red|green|blue|purple|amber|yellow|emerald|slate)-(50|100|200)\b/,
    note: "彩色填充底",
  },
];

/** 只允许出现在浮层组件的写法。 */
const scoped = [
  {
    pattern: /backdrop-blur/,
    note: "backdrop-blur 只用于浮层",
    allow: [
      // 视觉层：唯一的自研浮层容器。
      "src/components/ui/Panel.tsx",
      // 行为层（shadcn/Radix，见实施计划 P4）：逐个文件列，不按目录通配。
      "src/components/primitives/dialog.tsx",
      "src/components/primitives/alert-dialog.tsx",
      "src/components/primitives/tooltip.tsx",
    ],
  },
];

function walk(dir) {
  const entries = readdirSync(dir, { withFileTypes: true });
  const files = [];
  for (const entry of entries) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) files.push(...walk(path));
    else if (/\.(tsx?|css)$/.test(entry.name)) files.push(path);
  }
  return files;
}

const violations = [];
/**
 * 类名紧贴模板插值（`pl-10${...}`）时，Tailwind v4 扫描器会把整段当成无效候选，
 * 产物 CSS 里静默缺类，而 build / lint 都不会报错。按全文匹配，模板串可能跨行。
 */
const templateGlue = /className=\{`[^`]*?[A-Za-z0-9\-/]\$\{/g;
for (const file of walk(SOURCE_DIR)) {
  const normalized = file.replaceAll("\\", "/");
  const text = readFileSync(file, "utf8");
  text.split("\n").forEach((line, index) => {
    for (const rule of forbidden) {
      if (rule.pattern.test(line)) {
        violations.push(`${normalized}:${index + 1}  ${rule.note} → ${line.trim()}`);
      }
    }
    for (const rule of scoped) {
      if (!rule.pattern.test(line)) continue;
      // 只看真正写进 className 的地方，注释与文案里的词不算。
      if (!/className=/.test(line)) continue;
      if (rule.allow.some((allowed) => normalized === allowed)) continue;
      violations.push(`${normalized}:${index + 1}  ${rule.note} → ${line.trim()}`);
    }
  });
  for (const match of text.matchAll(templateGlue)) {
    const line = text.slice(0, match.index).split("\n").length;
    const snippet = match[0].replaceAll("\n", " ").slice(0, 90);
    violations.push(`${normalized}:${line}  className 模板串类名紧贴 \${ → ${snippet}`);
  }
}

if (violations.length > 0) {
  console.error(`设计规范检查未通过，共 ${violations.length} 处：`);
  for (const item of violations) console.error(`  ${item}`);
  process.exit(1);
}

console.log("设计规范检查通过：无旧 token，模糊只出现在浮层组件。");
