import { expect, it, vi } from 'vitest';
import { randomUUID } from 'node:crypto';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { BatchService } from '../src/main/conversion/batch';
import { identifyFile } from '../src/main/conversion/source-identity';
import { QueueCheckpoint } from '../src/main/conversion/queue-checkpoint';
import { createSavedQueue, savedQueueSchema } from '../src/main/files/saved-queue';
import { defaultSettings } from '../src/shared/settings';
import { applyReviewedSourceIdentities } from '../src/shared/reviewed-source';
import type { ConversionEvent, InputFile } from '../src/shared/types';
import { removeTestDirectory } from './helpers/temp';

it.each(['missing', 'changed'] as const)(
  'requires renewed review when an override identity is %s and continues other jobs',
  async (state) => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-reviewed-source-'));
    try {
      const files: InputFile[] = ['chosen.png', 'next.png'].map((name) => ({
        id: randomUUID(),
        path: join(directory, name),
        name,
        directory,
        extension: '.png',
        size: 5
      }));
      for (const file of files) await writeFile(file.path, 'input');
      files[0].encodingOverrides = { effort: 1 };
      if (state === 'changed') {
        files[0].reviewedSourceIdentity = await identifyFile(
          files[0].path,
          AbortSignal.timeout(12000)
        );
        await writeFile(files[0].path, 'changed bytes');
      }
      const events: ConversionEvent[] = [];
      const encode = vi.fn(async (_executable: string, args: string[]) => {
        await writeFile(args[1], 'jxl');
      });
      const batch = new BatchService((event) => events.push(event), encode);
      await batch.run(files, {
        ...defaultSettings(),
        outputMode: 'original',
        appendNames: false,
        encoderThreads: 1,
        maxJobs: 1,
        originalAction: 'delete',
        protectOriginals: false
      });
      expect(encode).toHaveBeenCalledTimes(1);
      expect(encode.mock.calls[0][1][0]).toBe(files[1].path);
      expect(events).toContainEqual(
        expect.objectContaining({
          type: 'file',
          fileId: files[0].id,
          status: 'needs-review',
          reviewIssue: 'source-changed'
        })
      );
      expect(events.at(-1)).toMatchObject({
        type: 'finished',
        summary: { succeeded: 1, failed: 0, needsReview: 1, cancelled: false }
      });
      expect(await readFile(files[0].path, 'utf8')).toBe(
        state === 'changed' ? 'changed bytes' : 'input'
      );
    } finally {
      await removeTestDirectory(directory);
    }
  }
);

it('persists approved identities through queues and rejects unrelated identity IDs', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-reviewed-persist-'));
  try {
    const file: InputFile = {
      id: randomUUID(),
      path: join(directory, 'chosen.iff'),
      name: 'chosen.iff',
      directory,
      extension: '.iff',
      size: 5,
      colorInterpretation: 'linear-srgb',
      encodingOverrides: { effort: 1 }
    };
    await writeFile(file.path, 'input');
    const identity = await identifyFile(file.path, AbortSignal.timeout(12000));
    expect(() => applyReviewedSourceIdentities([file], { [randomUUID()]: identity })).toThrow(
      'outside this queue'
    );
    const selected = applyReviewedSourceIdentities([file], { [file.id]: identity });
    expect(file.reviewedSourceIdentity).toBeUndefined();
    const saved = savedQueueSchema.parse(await createSavedQueue(selected, defaultSettings()));
    expect(saved.files[0].reviewedSourceIdentity).toEqual(identity);
    const checkpoint = new QueueCheckpoint(join(directory, 'checkpoint.json'));
    checkpoint.begin(selected, defaultSettings());
    expect(checkpoint.read()?.files[0].reviewedSourceIdentity).toEqual(identity);
  } finally {
    await removeTestDirectory(directory);
  }
});
