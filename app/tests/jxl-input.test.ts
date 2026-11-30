import { expect, it } from 'vitest';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { FileCatalog } from '../src/main/files/catalog';
import { planOutputs } from '../src/main/conversion/output';
import { defaultSettings } from '../src/shared/settings';
import { removeTestDirectory } from './helpers/temp';

it('accepts JXL input case-insensitively, deduplicates it, and protects every source from output', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-input-test-'));
  try {
    const first = join(directory, 'photo.png');
    const second = join(directory, 'photo.JXL');
    await writeFile(first, 'source PNG');
    await writeFile(second, 'original JXL');
    const catalog = new FileCatalog();
    const files = await catalog.add([first, second, second]);
    expect(files).toHaveLength(2);
    for (const existingAction of ['skip', 'overwrite', 'rename-old', 'rename-new'] as const) {
      const plans = await planOutputs(files, {
        ...defaultSettings(),
        appendNames: false,
        outputMode: 'original',
        existingAction
      });
      for (const plan of plans)
        expect(
          files.some((file) => file.path.toLowerCase() === plan.destination.toLowerCase())
        ).toBe(false);
    }
    expect(await readFile(second, 'utf8')).toBe('original JXL');
  } finally {
    await removeTestDirectory(directory);
  }
});
