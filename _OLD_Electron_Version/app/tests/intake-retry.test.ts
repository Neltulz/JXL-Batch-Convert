import { expect, it, vi } from 'vitest';
import { mkdtemp, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { removeTestDirectory } from './helpers/temp';
const state = vi.hoisted(() => ({
  failures: 0,
  calls: 0,
  onFailure: undefined as undefined | (() => void)
}));
vi.mock('node:fs/promises', async (importOriginal) => {
  const original = await importOriginal<typeof import('node:fs/promises')>();
  return {
    ...original,
    lstat: async (...args: Parameters<typeof original.lstat>) => {
      state.calls++;
      if (state.failures-- > 0) {
        state.onFailure?.();
        throw Object.assign(new Error('locked'), { code: 'EBUSY' });
      }
      return original.lstat(...args);
    }
  };
});
import { FileCatalog } from '../src/main/files/catalog';
it('retries a transient intake lock and succeeds', async () => {
  const root = await mkdtemp(join(tmpdir(), 'jxl-intake-retry-'));
  try {
    await writeFile(join(root, 'image.png'), 'image');
    state.failures = 1;
    state.calls = 0;
    state.onFailure = undefined;
    const result = await new FileCatalog().intake([root]);
    expect(result.files).toHaveLength(1);
    expect(result.errors).toEqual([]);
    expect(state.calls).toBeGreaterThan(1);
  } finally {
    await removeTestDirectory(root);
  }
});
it('cancels during transient-lock retry without reporting a read failure', async () => {
  const root = await mkdtemp(join(tmpdir(), 'jxl-intake-cancel-'));
  try {
    const controller = new AbortController();
    state.failures = 5;
    state.onFailure = () => controller.abort();
    const result = await new FileCatalog().intake([root], { signal: controller.signal });
    expect(result.cancelled).toBe(true);
    expect(result.errors).toEqual([]);
  } finally {
    state.onFailure = undefined;
    state.failures = 0;
    await removeTestDirectory(root);
  }
});
