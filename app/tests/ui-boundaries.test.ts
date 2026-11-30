import { readFileSync, readdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { expect, it } from 'vitest';

it('keeps generic UI free of converter services, filesystem APIs and IPC calls', () => {
  const root = resolve('src/renderer/src/components/ui');
  function inspect(directory: string): void {
    for (const entry of readdirSync(directory, { withFileTypes: true })) {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) inspect(path);
      else if (/\.(ts|svelte)$/.test(entry.name)) {
        const source = readFileSync(path, 'utf8');
        expect(source, path).not.toMatch(
          /window\.desktop|ipcRenderer|from\s+['"](?:electron|node:)|controller\.svelte|src\/main|shared\/settings/
        );
      }
    }
  }
  inspect(root);
});
