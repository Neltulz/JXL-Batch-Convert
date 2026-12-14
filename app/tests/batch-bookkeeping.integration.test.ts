import { afterEach, expect, it, vi } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, readdir, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { randomUUID } from 'node:crypto';
import { BatchService } from '../src/main/conversion/batch';
import { QueueCheckpoint } from '../src/main/conversion/queue-checkpoint';
import { runTool } from '../src/main/conversion/encoder';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { withSrgbChunk } from './helpers/png-color';
import { removeTestDirectory } from './helpers/temp';

const bin = resolve('bin');
let directory: string | undefined;
afterEach(async () => {
  vi.restoreAllMocks();
  if (directory) await removeTestDirectory(directory);
});

it.skipIf(process.platform !== 'win32' || !existsSync(join(bin, 'remove-original.exe'))).each([
  ['move', 'moved'],
  ['delete', 'deleted']
] as const)(
  'preserves the committed %s journal when the success checkpoint fails',
  async (action, status) => {
    directory = await mkdtemp(join(tmpdir(), 'jxl-bookkeeping-test-'));
    const source = join(directory, 'source.png');
    await runTool(
      join(bin, 'imagemagick/magick.exe'),
      ['-size', '4x3', 'xc:red', '-strip', `PNG24:${source}`],
      new AbortController().signal
    );
    await writeFile(source, withSrgbChunk(await readFile(source)));
    const original = await readFile(source);
    const events: ConversionEvent[] = [];
    const batch = new BatchService(
      (event) => events.push(event),
      undefined,
      { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
      join(bin, 'imagemagick/magick.exe')
    );
    const journal = join(directory, 'journal');
    batch.configureOriginals({ journalDirectory: journal, quiesceSource: async () => () => {} });
    batch.configureCheckpoint(join(directory, 'queue.json'));
    const recordOutcome = QueueCheckpoint.prototype.record;
    vi.spyOn(QueueCheckpoint.prototype, 'record').mockImplementation(function (
      this: QueueCheckpoint,
      id,
      result,
      state
    ) {
      if (state === 'succeeded') throw new Error('Success checkpoint unavailable.');
      return recordOutcome.call(this, id, result, state);
    });
    await batch.run(
      [
        {
          id: randomUUID(),
          path: source,
          name: 'source.png',
          directory,
          extension: '.png',
          size: original.length
        }
      ],
      {
        ...defaultSettings(join(bin, 'cjxl.exe')),
        originalAction: action,
        protectOriginals: false,
        keepOriginalIfNotSmaller: false,
        outputMode: 'original',
        appendNames: false
      }
    );
    expect(existsSync(source)).toBe(false);
    if (action === 'move')
      expect(await readFile(join(directory, defaultSettings().originalSubfolder, 'source [original].png'))).toEqual(original);
    const recordName = (await readdir(journal)).find((name) => name.endsWith('.json'))!;
    const record = JSON.parse(await readFile(join(journal, recordName), 'utf8'));
    expect(record).toMatchObject({ conversion: 'committed', status, phase: 'complete', action });
    expect(await batch.recovery()).toMatchObject([{ status }]);
    expect(events.at(-1)).toMatchObject({ type: 'finished', summary: { succeeded: 1, failed: 0 } });
    expect(events).toContainEqual(
      expect.objectContaining({
        type: 'file',
        status: 'success',
        original: expect.objectContaining({ status })
      })
    );
    expect(events).toContainEqual(
      expect.objectContaining({
        type: 'file',
        fileId: '',
        status: 'error',
        message: 'Success checkpoint unavailable.'
      })
    );
  }
);
