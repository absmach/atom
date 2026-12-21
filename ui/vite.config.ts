import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

/** Where the development server finds Atom: `make dev`'s, unless set. */
const atom = process.env.ATOM_URL ?? "http://127.0.0.1:8080";

export default defineConfig({
  // Atom serves the console here, beside its API.
  base: "/console/",
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": import.meta.dirname } },
  build: { chunkSizeWarningLimit: 700 },
  server: {
    host: "127.0.0.1",
    port: 3000,
    // Everything else is Atom's own, as it is where Atom serves the console.
    // It sees the address the browser asked, so that sign-in works.
    proxy: { "^/(?!console(/|$))": { target: atom, changeOrigin: false } },
  },
});
