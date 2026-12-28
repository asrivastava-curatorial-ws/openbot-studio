import { defineConfig } from "vite";

export default defineConfig({
  // Relative addresses, so an exported website works in any folder.
  base: "./",
  build: {
    target: "es2022",
    manifest: true,
    chunkSizeWarningLimit: 900,
    // Fonts stay files: the security policy and caching both prefer it.
    assetsInlineLimit: 0,
    rolldownOptions: { input: { studio: "index.html", chat: "chat.html", test: "test.html" } },
  },
  server: { proxy: { "/api": { target: "http://127.0.0.1:7788", ws: true }, "/hooks": "http://127.0.0.1:7788" } },
});
