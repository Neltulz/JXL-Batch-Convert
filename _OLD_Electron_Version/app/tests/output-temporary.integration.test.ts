import { expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, mkdir, readFile, readdir, rename, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { OutputTemporaryStore } from '../src/main/conversion/output-temporary';
import { removeTestDirectory } from './helpers/temp';

const helper = resolve('bin/remove-owned-temp.exe');
it.skipIf(process.platform !== 'win32' || !existsSync(helper))(
  'cleans only recorded, unchanged files owned by dead processes',
  async () => {
    const root = await mkdtemp(join(tmpdir(), 'jxl-output-owned-test-'));
    try {
      const output = join(root, 'output');
      const journal = join(root, 'journal');
      await mkdir(output);
      const store = new OutputTemporaryStore(journal, helper);
      const abandoned = await store.create(output);
      const replaced = await store.create(output);
      const active = await store.create(output);
      await writeFile(abandoned.path, 'partial');
      await writeFile(replaced.path, 'partial');
      const oldReplaced = join(output, 'moved-user-file');
      await rename(replaced.path, oldReplaced);
      await writeFile(replaced.path, 'user replacement');
      const unrelated = join(output, '.jxl-unrelated.tmp.jxl');
      await writeFile(unrelated, 'user file');
      for (const name of await readdir(journal)) {
        const path = join(journal, name);
        const record = JSON.parse(await readFile(path, 'utf8'));
        record.recordedAt = Date.now() - 8 * 86400000;
        if (record.path !== active.path) record.pid = 2147483647;
        await writeFile(path, JSON.stringify(record));
      }
      await store.cleanup();
      expect(existsSync(abandoned.path)).toBe(false);
      expect(await readFile(replaced.path, 'utf8')).toBe('user replacement');
      expect(existsSync(active.path)).toBe(true);
      expect(await readFile(unrelated, 'utf8')).toBe('user file');
      expect(await readFile(oldReplaced, 'utf8')).toBe('partial');
      expect(await readdir(journal)).toHaveLength(2);
    } finally {
      await removeTestDirectory(root);
    }
  },
  30000
);
