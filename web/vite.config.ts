import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { pwaShellPlugin, resolveAppVersion } from "./pwaShellPlugin.mjs";

// `npm run dev` serves the UI on :5173 and proxies /api to the Python server (bin/tp serve on :43032 or Docker on :3032).
export default defineConfig({
  plugins: [react(), tailwindcss(), pwaShellPlugin()],
  define: {
    __TP_APP_VERSION__: JSON.stringify(resolveAppVersion()),
  },
  server: { port: 5173, proxy: { "/api": "http://127.0.0.1:43032" } },
  build: { outDir: "dist", emptyOutDir: true },
});
