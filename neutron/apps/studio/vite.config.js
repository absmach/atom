import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// `pnpm dev` serves the UI with hot reload and sends /api to a running
// `neutron studio` (default port 4321).
export default defineConfig({
  plugins: [svelte()],
  base: './',
  build: { outDir: 'build', emptyOutDir: true, chunkSizeWarningLimit: 2500 },
  server: { proxy: { '/api': 'http://127.0.0.1:4321' } }
});
