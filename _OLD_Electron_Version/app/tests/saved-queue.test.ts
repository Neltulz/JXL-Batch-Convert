import { expect, it } from 'vitest';
import { mkdtemp, rename, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { randomUUID } from 'node:crypto';
import {
  createSavedQueue,
  savedFileMatches,
  savedQueueSchema
} from '../src/main/files/saved-queue';
import { defaultSettings } from '../src/shared/settings';
import { removeTestDirectory } from './helpers/temp';
import { identifyFile } from '../src/main/conversion/source-identity';

it('saves and revalidates file identity, including replacement at the same path', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-saved-queue-'));
  try {
    const path = join(directory, 'image.png');
    await writeFile(path, 'image');
    const saved = savedQueueSchema.parse(
      await createSavedQueue(
        [
          {
            id: randomUUID(),
            path,
            name: 'image.png',
            directory,
            extension: '.png',
            size: 5,
            relativeDirectory: 'nested'
          }
        ],
        defaultSettings()
      )
    );
    expect(saved.version).toBe(3);
    if (saved.version !== 3) throw new Error('Expected version 3');
    expect(await savedFileMatches(path, saved.files[0].identity)).toBe(true);
    await rename(path, join(directory, 'old.png'));
    await writeFile(path, 'image');
    expect(await savedFileMatches(path, saved.files[0].identity)).toBe(false);
    expect(
      savedQueueSchema.parse({
        version: 2,
        files: [{ path, relativeDirectory: '' }],
        settings: defaultSettings()
      }).version
    ).toBe(2);
  } finally {
    await removeTestDirectory(directory);
  }
});

it('retains explicit EXR channel choices with the reviewed source identity', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-saved-exr-'));
  try {
    const path = join(directory, 'layers.exr');
    await writeFile(path, 'fixture');
    const reviewedSourceIdentity = await identifyFile(path, AbortSignal.timeout(12000));
    const saved = savedQueueSchema.parse(
      await createSavedQueue(
        [
          {
            id: randomUUID(),
            path,
            name: 'layers.exr',
            directory,
            extension: '.exr',
            size: 7,
            exrSelection: { layer: 'beauty' },
            reviewedSourceIdentity
          }
        ],
        defaultSettings()
      )
    );
    expect(saved.files[0]).toMatchObject({
      exrSelection: { layer: 'beauty' },
      reviewedSourceIdentity
    });
    if (saved.version !== 3) throw new Error('Expected version 3');
    expect(await savedFileMatches(path, saved.files[0].identity)).toBe(true);
    await writeFile(path, 'changed');
    expect(await savedFileMatches(path, saved.files[0].identity)).toBe(false);
  } finally {
    await removeTestDirectory(directory);
  }
});
