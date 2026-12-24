import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
// @ts-expect-error type error without @types/node package
import process from "node:process";
const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [react(), tailwindcss()],

  resolve: {
    alias: {
      "@": new URL("./src", import.meta.url).pathname,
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
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching Rust sources and Cargo build output
      ignored: ["**/src-tauri/**", "**/target/**", "**/crates/**"],
    },
  },

  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["./src/test/setup.tsx"],
    // Measured: the slowest test in the suite (a `SettingsPage` font-family row,
    // no per-test override) took 4997 ms of this 5000 ms budget on a full run
    // under CPU contention — cold Vite transform plus runner load is enough to
    // cross it. The 15s/10s per-test overrides already in the suite are the
    // precedent for raising the shared default rather than adding more of those.
    testTimeout: 20_000,
  },
}));
