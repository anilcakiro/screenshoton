import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import path from "node:path";

const host = process.env.TAURI_DEV_HOST;

// Tauri expects a fixed port and shows Rust errors instead of clearing the screen.
export default defineConfig({
  base: "./",
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  resolve: {
    alias: {
      "@wareon": path.resolve(import.meta.dirname, "./src/components/wareon"),
      "@layouts": path.resolve(import.meta.dirname, "./src/layouts"),
      "@stores": path.resolve(import.meta.dirname, "./src/stores"),
      "@pages": path.resolve(import.meta.dirname, "./src/pages"),
      "@i18n": path.resolve(import.meta.dirname, "./src/i18n"),
      "@assets": path.resolve(import.meta.dirname, "./src/assets"),
    },
  },
  server: {
    port: 5173,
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
      ignored: ["**/src-tauri/**"],
    },
  },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: process.env.TAURI_ENV_PLATFORM == "windows" ? "chrome105" : "safari13",
    minify: !process.env.TAURI_ENV_DEBUG,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
});
