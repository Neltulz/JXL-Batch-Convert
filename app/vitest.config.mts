import { defineConfig } from 'vitest/config';
export default defineConfig({
  test: {
    include: ['tests/**/*.test.ts'],
    exclude: ['tests/ui/**', 'node_modules/**'],
    environment: 'node'
  }
});
