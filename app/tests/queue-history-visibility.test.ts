import { expect, it } from 'vitest';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { QueueHistoryVisibility } from '../src/main/conversion/queue-history-visibility';

it('clears sidebar history across reloads without touching recovery records, while showing new results', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'jxl-history-'));
  try {
    const store = join(dir, 'hidden.json'),
      archive = join(dir, 'archive.json');
    await writeFile(archive, 'recovery record');
    const rows = { a: { name: 'one', status: 'error' as const, message: 'old' } };
    const archives = [{ path: archive, files: [] }];
    const visibility = new QueueHistoryVisibility(store);
    visibility.clearResults(rows);
    visibility.clearArchives(archives);
    const restored = new QueueHistoryVisibility(store);
    expect(restored.visibleResults(rows)).toEqual([]);
    expect(restored.visibleArchives(archives)).toEqual([]);
    expect(await readFile(archive, 'utf8')).toBe('recovery record');
    expect(restored.visibleResults({ a: { ...rows.a, message: 'new failure' } })).toHaveLength(1);
    expect(restored.visibleArchives([{ path: join(dir, 'new.json'), files: [] }])).toHaveLength(1);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
