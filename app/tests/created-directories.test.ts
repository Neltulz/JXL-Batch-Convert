import { expect, it } from 'vitest';
import { mkdtemp, mkdir, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomUUID } from 'node:crypto';
import { CreatedDirectories } from '../src/main/conversion/created-directories';
import { BatchService } from '../src/main/conversion/batch';
import { defaultSettings } from '../src/shared/settings';

it('removes only newly created empty directories, including nested folders', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'jxl-created-dirs-'));
  try {
    const existing = join(dir, 'existing');
    await mkdir(existing);
    const tracker = new CreatedDirectories();
    await Promise.all([
      tracker.prepare(join(existing, 'new', 'nested', 'a.jxl')),
      tracker.prepare(join(existing, 'new', 'nested', 'b.jxl'))
    ]);
    await tracker.cleanup();
    await expect(stat(join(existing, 'new'))).rejects.toMatchObject({ code: 'ENOENT' });
    expect((await stat(existing)).isDirectory()).toBe(true);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

it('removes an output folder after a batch fails before committing a file', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'jxl-empty-output-'));
  try {
    const source = join(dir, 'source.png');
    await writeFile(source, 'source');
    const events: unknown[] = [];
    const batch = new BatchService(
      (event) => events.push(event),
      async () => {
        throw new Error('Encoder failed');
      }
    );
    await batch.run(
      [
        {
          id: randomUUID(),
          path: source,
          directory: dir,
          name: 'source.png',
          extension: '.png',
          size: 6
        }
      ],
      {
        ...defaultSettings('fake-encoder'),
        outputMode: 'subfolder',
        subfolder: 'output',
        originalAction: 'keep'
      }
    );
    expect(events).toContainEqual(expect.objectContaining({ type: 'file', status: 'error' }));
    await expect(stat(join(dir, 'output'))).rejects.toMatchObject({ code: 'ENOENT' });
    expect(await readFile(source, 'utf8')).toBe('source');
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

it('keeps folders containing output and never removes a pre-existing empty folder', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'jxl-created-dirs-'));
  try {
    const existing = join(dir, 'existing');
    await mkdir(existing);
    const tracker = new CreatedDirectories();
    await tracker.prepare(join(existing, 'a.jxl'));
    await tracker.prepare(join(dir, 'output', 'b.jxl'));
    await writeFile(join(dir, 'output', 'b.jxl'), 'content');
    await tracker.cleanup();
    expect((await stat(existing)).isDirectory()).toBe(true);
    expect(await readFile(join(dir, 'output', 'b.jxl'), 'utf8')).toBe('content');
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
