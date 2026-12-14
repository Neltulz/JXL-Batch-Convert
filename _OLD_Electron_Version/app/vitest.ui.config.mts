import { resolve } from 'node:path';
import { defineConfig } from 'vitest/config';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  plugins: [svelte({ configFile: resolve('svelte.config.js') })],
  server: { hmr: false },
  resolve: { conditions: ['browser'] },
  test: {
    include: ['tests/ui/**/*.test.ts'],
    environment: 'happy-dom',
    setupFiles: ['tests/ui/setup.ts']
  }
});
