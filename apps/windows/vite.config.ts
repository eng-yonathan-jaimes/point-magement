import { defineConfig } from "vite";

// Tauri expects a fixed port and fails if it is taken, rather than silently
// serving the app somewhere the window will not look.
export default defineConfig({
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      // src-tauri is watched by cargo, not vite. Watching it here causes a
      // reload storm on every incremental Rust build.
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    // Matches the WebView2 runtime Tauri ships against on Windows.
    target: "chrome105",
    minify: process.env.TAURI_ENV_DEBUG ? false : "esbuild",
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
});
