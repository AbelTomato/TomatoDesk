import js from "@eslint/js";
import reactHooks from "eslint-plugin-react-hooks";
import reactRefresh from "eslint-plugin-react-refresh";
import globals from "globals";
import tseslint from "typescript-eslint";

export default tseslint.config(
  // `vendor` 与 `.workbuddy-ai` 都是 gitignore 的本地目录：前者是跨仓构建时
  // clone 进来的 Router / TomatoAgent 源码，后者是 Agent 的临时脚本与记忆。
  // 两者都不归本仓管，扫进来只会用上千条外部告警淹没真正的错误。
  { ignores: ["dist", "artifacts", "src-tauri/target", "vendor", ".workbuddy-ai"] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    files: ["**/*.{ts,tsx}"],
    languageOptions: {
      ecmaVersion: 2020,
      globals: globals.browser,
    },
    plugins: {
      "react-hooks": reactHooks,
      "react-refresh": reactRefresh,
    },
    rules: {
      ...reactHooks.configs.recommended.rules,
      "react-refresh/only-export-components": ["warn", { allowConstantExport: true }],
      // Markdown 渲染不产生 innerHTML；出现这个属性说明有人绕过了 sanitize 链路。
      "no-restricted-syntax": [
        "error",
        {
          selector: "JSXAttribute[name.name='dangerouslySetInnerHTML']",
          message: "不要使用 dangerouslySetInnerHTML，Markdown 请走 react-markdown + sanitize。",
        },
      ],
    },
  },
  {
    files: ["vite.config.ts", "eslint.config.js", "scripts/**/*.mjs"],
    languageOptions: {
      globals: globals.node,
    },
  },
);
