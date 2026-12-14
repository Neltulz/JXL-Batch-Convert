import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { resolve } from 'node:path';

export default defineConfig({
  root: 'src/renderer',
  plugins: [svelte({ configFile: resolve('svelte.config.js') })],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: { outDir: '../../dist', emptyOutDir: true },
});
