import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// The admin panel and public leaderboard. Served in a browser and wrapped
// by the Tauri desktop app (apps/windows), which expects this port.
export default defineConfig({
  plugins: [svelte()],
  server: {
    // Listen on the LAN too, so phones and other PCs can open the panel.
    host: true,
    port: 5173,
    strictPort: true,
  },
  build: {
    target: "es2022",
  },
});
