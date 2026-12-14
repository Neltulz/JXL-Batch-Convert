import { expect, it } from 'vitest';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomUUID } from 'node:crypto';
import { OriginalJournal } from '../src/main/conversion/original-journal';
import { removeTestDirectory } from './helpers/temp';

it('persists individual and bulk dismissals without changing journal or source files', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-review-dismiss-'));
  try {
    const journal = new OriginalJournal(join(directory, 'journal'));
    const ids = [randomUUID(), randomUUID(), randomUUID()];
    const source = join(directory, 'original.txt');
    await writeFile(source, 'untouched');
    for (const id of ids)
      await journal.write({
        version: 1,
        id,
        fileId: id,
        sourcePath: source,
        outputPath: 'out.jxl',
        status: 'kept',
        reasons: ['review'],
        message: 'Kept',
        conversion: 'failed',
        action: 'keep',
        phase: 'complete',
        updatedAt: '',
        settings: {} as never
      });
    const before = await readFile(join(directory, 'journal', `${ids[0]}.json`));
    await journal.dismiss([ids[0]]);
    expect(
      (await new OriginalJournal(join(directory, 'journal')).recover()).map((r) => r.id).sort()
    ).toEqual(ids.slice(1).sort());
    await journal.dismiss(ids.slice(1));
    await journal.dismiss(ids);
    expect(await new OriginalJournal(join(directory, 'journal')).recover()).toEqual([]);
    expect(await readFile(join(directory, 'journal', `${ids[0]}.json`))).toEqual(before);
    expect(await readFile(source, 'utf8')).toBe('untouched');
    await expect(journal.dismiss(['../other'])).rejects.toThrow();
  } finally {
    await removeTestDirectory(directory);
  }
});
