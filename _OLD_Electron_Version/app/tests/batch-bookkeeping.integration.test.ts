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
    const recordOutcome = QueueCheckpoint.prototype.recordDurably;
    vi.spyOn(QueueCheckpoint.prototype, 'recordDurably').mockImplementation(function (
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
      expect(
        await readFile(
          join(directory, defaultSettings().originalSubfolder, 'source [original].png')
        )
      ).toEqual(original);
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

it.skipIf(process.platform !== 'win32' || !existsSync(join(bin, 'remove-original.exe')))(
  'retries temporary checkpoint permission failures and completes the batch',
  async () => {
    directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-lock-test-'));
    const source = join(directory, 'source.png');
    await runTool(
      join(bin, 'imagemagick/magick.exe'),
      ['-size', '4x3', 'xc:red', '-strip', `PNG24:${source}`],
      AbortSignal.timeout(30000)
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
    batch.configureOriginals({
      journalDirectory: join(directory, 'journal'),
      quiesceSource: async () => () => {}
    });
    const checkpoint = join(directory, 'queue.json');
    batch.configureCheckpoint(checkpoint);
    const realRecord = QueueCheckpoint.prototype.recordDurably;
    let attempts = 0;
    vi.spyOn(QueueCheckpoint.prototype, 'recordDurably').mockImplementation(function (
      this: QueueCheckpoint,
      ...args
    ) {
      if (++attempts <= 2)
        throw Object.assign(new Error('Simulated transient lock'), { code: 'EPERM' });
      return realRecord.apply(this, args);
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
        originalAction: 'keep',
        protectOriginals: true,
        outputMode: 'original',
        appendNames: false,
        effort: 1
      }
    );
    expect(attempts).toBeGreaterThanOrEqual(3);
    expect(events.at(-1)).toMatchObject({ type: 'finished', summary: { succeeded: 1, failed: 0 } });
    expect(await readFile(source)).toEqual(original);
    expect(Object.values(new QueueCheckpoint(checkpoint).read()!.states)).toEqual(['succeeded']);
  },
  30000
);

it.skipIf(process.platform !== 'win32' || !existsSync(join(bin, 'remove-original.exe')))(
  'retains every checkpoint result with eight concurrent workers and a transient lock',
  async () => {
    directory = await mkdtemp(join(tmpdir(), 'jxl-checkpoint-concurrent-'));
    const seed = join(directory, 'seed.png');
    await runTool(
      join(bin, 'imagemagick/magick.exe'),
      ['-size', '4x3', 'xc:red', '-strip', `PNG24:${seed}`],
      AbortSignal.timeout(30000)
    );
    const bytes = withSrgbChunk(await readFile(seed));
    const files = [];
    for (let i = 0; i < 12; i++) {
      const name = `input-${i}.png`;
      const path = join(directory, name);
      await writeFile(path, bytes);
      files.push({
        id: randomUUID(),
        path,
        name,
        directory,
        extension: '.png',
        size: bytes.length
      });
    }
    const events: ConversionEvent[] = [];
    const batch = new BatchService(
      (event) => events.push(event),
      undefined,
      { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
      join(bin, 'imagemagick/magick.exe')
    );
    batch.configureOriginals({
      journalDirectory: join(directory, 'journal'),
      quiesceSource: async () => () => {}
    });
    const checkpointPath = join(directory, 'queue.json');
    batch.configureCheckpoint(checkpointPath);
    const record = QueueCheckpoint.prototype.recordDurably;
    let failures = 0;
    vi.spyOn(QueueCheckpoint.prototype, 'recordDurably').mockImplementation(function (
      this: QueueCheckpoint,
      ...args
    ) {
      if (failures++ < 2) throw Object.assign(new Error('temporary lock'), { code: 'EPERM' });
      return record.apply(this, args);
    });
    await batch.run(files, {
      ...defaultSettings(join(bin, 'cjxl.exe')),
      originalAction: 'keep',
      outputMode: 'original',
      appendNames: false,
      effort: 1,
      maxJobs: 8,
      encoderThreads: 1
    });
    expect(events.at(-1), JSON.stringify(events)).toMatchObject({
      type: 'finished',
      summary: { succeeded: 12, failed: 0 }
    });
    const saved = new QueueCheckpoint(checkpointPath).read()!;
    expect(Object.values(saved.states)).toEqual(Array(12).fill('succeeded'));
    expect(Object.keys(saved.results ?? {})).toHaveLength(12);
    for (const file of files) expect(await readFile(file.path)).toEqual(bytes);
  },
  60000
);
