import { expect, it } from 'vitest';
import { mkdtemp, mkdir, readdir, rm, utimes, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { randomUUID } from 'node:crypto';
import { cleanupTemporaryDirectories } from '../src/main/conversion/temporary-directory';

it('cleans only old marked directories of inactive processes containing known files', async () => {
  const root = await mkdtemp(join(tmpdir(), 'jxl-owned-cleanup-test-'));
  try {
    for (const [name, pid, extra] of [
      ['jxl-raster-Ab12Cd', 2147483647, false],
      ['jxl-avif-Ab12Cd', process.pid, false],
      ['jxl-jxr-Ab12Cd', 2147483647, true]
    ] as const) {
      const dir = join(root, name);
      await mkdir(dir);
      await writeFile(
        join(dir, '.jxl-owned-temp.json'),
        JSON.stringify({
          version: 1,
          owner: 'jxl-batch-convert',
          directory: name,
          pid,
          id: randomUUID()
        })
      );
      await writeFile(join(dir, extra ? 'unknown-user-file' : 'decoded.png'), 'data');
      const old = new Date(Date.now() - 8 * 86400000);
      await utimes(dir, old, old);
    }
    await cleanupTemporaryDirectories(root);
    expect((await readdir(root)).sort()).toEqual(['jxl-avif-Ab12Cd', 'jxl-jxr-Ab12Cd']);
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
