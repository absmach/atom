import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Built into build/, which the desktop app serves (`make run`).
export default defineConfig({
  plugins: [svelte()],
  base: './',
  build: { outDir: 'build', emptyOutDir: true, chunkSizeWarningLimit: 2500 }
});
