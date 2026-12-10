import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath, URL } from "node:url";
import process from "node:process";
import tailwindcss from "@tailwindcss/vite";
const host = process.env.TAURI_DEV_HOST;
const isWindows = process.platform === "win32";

const windowsWebviewCompatibility: Plugin = {
  name: "tomatodesk-disable-vite-client",
  configureServer(server) {
    server.middlewares.use((request, response, next) => {
      if (request.url?.startsWith("/@vite/client")) {
        response.statusCode = 200;
        response.setHeader("Content-Type", "application/javascript");
        response.end(`
          export const createHotContext = () => ({ accept() {}, dispose() {}, prune() {}, on() {}, send() {}, invalidate() {}, decline() {} });
          const styles = new Map();
          export const updateStyle = (id, content) => {
            let style = styles.get(id);
            if (!style) {
              style = document.createElement("style");
              style.setAttribute("data-vite-dev-id", id);
              document.head.appendChild(style);
              styles.set(id, style);
            }
            style.textContent = content;
          };
          export const removeStyle = (id) => {
            styles.get(id)?.remove();
            styles.delete(id);
          };
        `);
        return;
      }
      next();
    });
  },
  transformIndexHtml: {
    order: "post" as const,
    handler(html: string) {
      return html.replace(/<script type="module" src="\/@vite\/client"><\/script>\s*/g, "");
    },
  },
};

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [
    react(),
    tailwindcss(),
    // Tauri's Windows WebView does not need HMR, but CSS modules still need style injection.
    ...(isWindows ? [windowsWebviewCompatibility] : []),
  ],

  // 路径别名：必须与 tsconfig.json 的 compilerOptions.paths 保持一致。
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || "127.0.0.1",
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : isWindows
        ? false
        : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
  // `vendor/` 是跨仓构建的输入（不进仓库）。里面的 `*.test.mjs` 属于
  // TomatoAgent 自己的测试运行器，vitest 捡起来只会报「No test suite found」，
  // 把本仓库的 `pnpm test` 染成红色。
  test: {
    exclude: ["**/node_modules/**", "**/dist/**", "vendor/**"],
  },
}));
