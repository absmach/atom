import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// `proton serve` and the desktop app serve what this builds. There is no
// proxy for development: the server answers only pages it served itself, so
// build with `--watch` and reload.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  build: { chunkSizeWarningLimit: 1200 },
});
