import { defineConfig } from "vite";

export default defineConfig({
  server: {
    port: 5173,
    headers: {
      // Not required by the OPFS SyncAccessHandle pool VFS, which is why
      // this app does not need SharedArrayBuffer. Kept as a comment rather
      // than as headers so nobody adds a dependency that quietly needs
      // cross-origin isolation and then finds it already enabled:
      //   Cross-Origin-Opener-Policy: same-origin
      //   Cross-Origin-Embedder-Policy: require-corp
    },
  },
  build: {
    target: "es2022",
  },
  worker: {
    format: "es",
  },
  optimizeDeps: {
    // The wasm-pack output is generated at build time by `npm run wasm`.
    // Pre-bundling it races that step.
    exclude: ["./src/wasm/pm_wasm.js"],
  },
});
