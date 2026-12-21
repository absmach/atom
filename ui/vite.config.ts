import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { gzipSync } from "node:zlib";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

/** Where the development server finds Atom: `make dev`'s, unless set. */
const atom = process.env.ATOM_URL ?? "http://127.0.0.1:8080";

export default defineConfig({
  // Atom serves the console here, beside its API.
  base: "/console/",
  plugins: [react(), tailwindcss(), compressed()],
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

/** A `.gz` beside each file of text, which Atom sends to browsers as it is. */
function compressed(): Plugin {
  return {
    name: "compressed",
    apply: "build",
    writeBundle({ dir = "" }) {
      for (const name of readdirSync(dir, {
        recursive: true,
        encoding: "utf8",
      }))
        if (/\.(js|css|html)$/.test(name)) {
          const file = path.join(dir, name);
          writeFileSync(
            `${file}.gz`,
            gzipSync(readFileSync(file), { level: 9 }),
          );
        }
    },
  };
}
