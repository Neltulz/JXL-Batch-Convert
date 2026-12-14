import { removeTestDirectory } from './helpers/temp';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { availableParallelism, freemem, tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { randomUUID } from 'node:crypto';
import { BatchService } from '../src/main/conversion/batch';
import { encoderArguments } from '../src/main/conversion/arguments';
import { commitOutput, planOutputs } from '../src/main/conversion/output';
import { ConversionCancelled } from '../src/main/conversion/encoder';
import { QueueCheckpoint } from '../src/main/conversion/queue-checkpoint';
import { defaultSettings } from '../src/shared/settings';
import { recommendedJobCount, balancedEncoderThreads } from '../src/shared/cpu-recommendations';
import type { ConversionEvent, InputFile, Settings } from '../src/shared/types';

let directory: string;
let settings: Settings;
const input = (name: string): InputFile => ({
  id: randomUUID(),
  path: join(directory, name),
  directory,
  name,
  extension: '.png',
  size: 100
});
beforeEach(async () => {
  directory = await mkdtemp(join(tmpdir(), 'jxl-conversion-test-'));
  settings = { ...defaultSettings('encoder'), outputMode: 'original', appendNames: false };
});

it.each(['skip', 'rename-new'] as const)(
  'does not replace an output created after planning under %s',
  async (existingAction) => {
    const destination = join(directory, 'occupied.jxl');
    const temporary = join(directory, 'temp.jxl');
    await writeFile(destination, 'external');
    await writeFile(temporary, 'encoded');
    await expect(
      commitOutput(temporary, destination, { ...settings, existingAction })
    ).rejects.toMatchObject({ code: 'EEXIST' });
    expect(await readFile(destination, 'utf8')).toBe('external');
    expect(await readFile(temporary, 'utf8')).toBe('encoded');
  }
);
it('does not overwrite a backup created externally after planning', async () => {
  const destination = join(directory, 'photo.jxl');
  const temporary = join(directory, 'temp.jxl');
  await writeFile(destination, 'existing output');
  const [plan] = await planOutputs([input('photo.png')], {
    ...settings,
    existingAction: 'rename-old'
  });
  await writeFile(plan.backup!, 'external original');
  await writeFile(temporary, 'encoded');
  await expect(
    commitOutput(temporary, destination, { ...settings, existingAction: 'rename-old' }, plan.backup)
  ).rejects.toMatchObject({ code: 'EEXIST' });
  expect(await readFile(plan.backup!, 'utf8')).toBe('external original');
  expect(await readFile(destination, 'utf8')).toBe('existing output');
  expect(await readFile(temporary, 'utf8')).toBe('encoded');
});
it('retains the existing output if publishing a missing temporary fails', async () => {
  const destination = join(directory, 'photo.jxl');
  const backup = join(directory, 'photo.old.jxl');
  await writeFile(destination, 'existing output');
  await expect(
    commitOutput(
      join(directory, 'missing.jxl'),
      destination,
      {
        ...settings,
        existingAction: 'rename-old'
      },
      backup
    )
  ).rejects.toMatchObject({ code: 'ENOENT' });
  expect(await readFile(destination, 'utf8')).toBe('existing output');
  await expect(readFile(backup)).rejects.toMatchObject({ code: 'ENOENT' });
});
afterEach(async () => {
  vi.restoreAllMocks();
  await removeTestDirectory(directory);
});

it('aborts and drains active workers before reporting a checkpoint failure as finished', async () => {
  const files = [input('one.png'), input('two.png'), input('three.png')];
  for (const file of files) await writeFile(file.path, 'input');
  let secondStarted!: () => void;
  const secondReady = new Promise<void>((resolve) => {
    secondStarted = resolve;
  });
  let releaseCleanup!: () => void;
  const cleanup = new Promise<void>((resolve) => {
    releaseCleanup = resolve;
  });
  let checkpointFailed!: () => void;
  const failure = new Promise<void>((resolve) => {
    checkpointFailed = resolve;
  });
  const set = QueueCheckpoint.prototype.setDurably;
  vi.spyOn(QueueCheckpoint.prototype, 'setDurably').mockImplementation(function (
    this: QueueCheckpoint,
    id,
    state
  ) {
    if (id === files[2].id && state === 'active') {
      checkpointFailed();
      throw new Error('Checkpoint disk is full.');
    }
    return set.call(this, id, state);
  });
  const events: ConversionEvent[] = [];
  let secondSignal: AbortSignal | undefined;
  let calls = 0;
  let cleaned = false;
  const batch = new BatchService(
    (event) => events.push(event),
    async (_exe, args, signal) => {
      calls++;
      if (calls === 1) {
        await secondReady;
        await writeFile(args[1], 'output');
        return;
      }
      secondSignal = signal;
      secondStarted();
      await cleanup;
      cleaned = true;
      throw new ConversionCancelled();
    }
  );
  batch.configureCheckpoint(join(directory, 'queue.json'));
  const running = batch.run(files, { ...settings, maxJobs: 2, encoderThreads: 2 });
  try {
    await failure;
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(secondSignal?.aborted).toBe(true);
    expect(batch.running).toBe(true);
    expect(events.some((event) => event.type === 'finished')).toBe(false);
  } finally {
    releaseCleanup();
    await running;
  }
  expect(cleaned).toBe(true);
  expect(batch.running).toBe(false);
  expect(calls).toBe(2);
  expect(events.at(-1)).toMatchObject({ type: 'finished' });
  expect(events).toContainEqual(
    expect.objectContaining({ type: 'file', status: 'error', message: 'Checkpoint disk is full.' })
  );
});

it('pauses before starting the next file and resumes without repeating completed work', async () => {
  const files = [input('one.png'), input('two.png')];
  for (const file of files) await writeFile(file.path, 'input');
  let started!: () => void;
  let release!: () => void;
  const firstStarted = new Promise<void>((resolve) => {
    started = resolve;
  });
  const firstRelease = new Promise<void>((resolve) => {
    release = resolve;
  });
  let calls = 0;
  const batch = new BatchService(
    () => {},
    async (_exe, args) => {
      calls++;
      if (calls === 1) {
        started();
        await firstRelease;
      }
      await writeFile(args[1], 'output');
    }
  );
  const running = batch.run(files, { ...settings, maxJobs: 1, encoderThreads: 2 });
  await firstStarted;
  batch.setPaused(true);
  release();
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(calls).toBe(1);
  batch.setPaused(false);
  await running;
  expect(calls).toBe(2);
});

describe('encoder arguments', () => {
  it.each(['jpg', 'jpeg', 'jpe', 'jfif'])('enables JPEG transcoding for .%s', (extension) => {
    expect(
      encoderArguments(`input.${extension}`, 'out.jxl', { ...settings, forceVardct: false }, 1)
    ).toContain('--lossless_jpeg=1');
  });
  it.each([8, 10, 12, 16] as const)(
    'honors %s-bit output even when JPEG transcoding is requested',
    (outputBitDepth) => {
      const args = encoderArguments(
        'input.jpg',
        'out.jxl',
        { ...settings, forceVardct: false, outputBitDepth },
        1,
        true
      );
      expect(args).toContain(`--override_bitdepth=${outputBitDepth}`);
      expect(args).toContain('--lossless_jpeg=0');
      expect(args).toContain('--distance=1');
      expect(encoderArguments('input.png', 'out.jxl', settings, 1).join(' ')).not.toContain(
        'override_bitdepth'
      );
    }
  );
  it('uses the actual thread flag and forwards advanced encoding settings as individual arguments', () => {
    const args = encoderArguments(
      'image with spaces.png',
      'output.jxl',
      { ...settings, distance: 1, mathMode: 'vardct', progressive: true, noise: true },
      3
    );
    expect(args).toContain('--num_threads=3');
    expect(args).not.toContain('-j');
    expect(args).toContain('--progressive');
    expect(args).toContain('--photon_noise_iso=10');
    expect(args[0]).toBe('image with spaces.png');
  });
  it('does not apply pixel-encoding flags to lossless JPEG transcoding', () => {
    const args = encoderArguments('input.jpg', 'out.jxl', settings, 1, true);
    expect(args).toContain('--lossless_jpeg=1');
    expect(args.some((arg) => arg.startsWith('--distance'))).toBe(false);
  });
  it('applies advanced options to pixels, but not JPEG transcoding', () => {
    const advanced: Settings = {
      ...settings,
      fasterDecoding: 3,
      alphaDistance: 1.5,
      keepInvisible: false,
      progressive: true,
      groupOrder: 'center',
      buffering: 'streaming'
    };
    const args = encoderArguments('input.png', 'out.jxl', advanced, 1);
    expect(args).toEqual(
      expect.arrayContaining([
        '--faster_decoding=3',
        '--alpha_distance=1.5',
        '--keep_invisible=0',
        '--group_order=1',
        '--buffering=1'
      ])
    );
    const transcode = encoderArguments('input.jpg', 'out.jxl', advanced, 1, true);
    expect(transcode).not.toContain('--keep_invisible=0');
    expect(transcode).not.toContain('--alpha_distance=1.5');
    expect(
      encoderArguments('input.png', 'out.jxl', { ...advanced, progressive: false }, 1)
    ).not.toContain('--group_order=1');
  });
});

describe('output handling and scheduling', () => {
  it('allows cancellation before metadata inspection without counting files as failed', async () => {
    const events: ConversionEvent[] = [];
    let encoded = false;
    const batch = new BatchService(
      (event) => {
        events.push(event);
        if (event.type === 'started') batch.cancel();
      },
      async () => {
        encoded = true;
      }
    );
    await batch.run([input('photo.png')], settings);
    expect(encoded).toBe(false);
    expect(events.at(-1)).toMatchObject({
      type: 'finished',
      summary: { cancelled: true, failed: 0, succeeded: 0 }
    });
  });
  it('reserves distinct destinations for inputs with identical stems', async () => {
    const plans = await planOutputs([input('same.png'), input('same.jpg')], settings);
    expect(new Set(plans.map((plan) => plan.destination)).size).toBe(2);
  });
  it('records invalid Windows output names before starting conversions', async () => {
    expect(
      await planOutputs([input('photo.png')], { ...settings, outputPrefix: 'CON.' })
    ).toMatchObject([{ preparationError: expect.stringContaining('valid Windows filename') }]);
    expect(
      await planOutputs([input('photo.png')], { ...settings, outputPrefix: 'invalid:' })
    ).toMatchObject([{ preparationError: expect.stringContaining('valid Windows filename') }]);
  });
  it('continues valid files when another output filename is too long and keeps every source intact', async () => {
    const files = [input(`${'a'.repeat(249)}.png`), input('short.png')];
    for (const file of files) await writeFile(file.path, 'input');
    const events: ConversionEvent[] = [];
    const encoded: string[] = [];
    const batch = new BatchService(
      (event) => events.push(event),
      async (_encoder, args) => {
        encoded.push(args[0]);
        await writeFile(args[1], 'jxl');
      }
    );
    await batch.run(files, { ...settings, appendNames: true, originalAction: 'keep' });
    expect(encoded).toEqual([files[1].path]);
    expect(events).toContainEqual(
      expect.objectContaining({
        type: 'file',
        fileId: files[0].id,
        status: 'error',
        message: expect.stringContaining('valid Windows filename')
      })
    );
    expect(events.at(-1)).toMatchObject({ type: 'finished', summary: { succeeded: 1, failed: 1 } });
    for (const file of files) expect(await readFile(file.path, 'utf8')).toBe('input');
  });
  it('names a JPEG fallback for the actual transcoded result and preserves its source', async () => {
    const file = { ...input('photo.jpg'), extension: '.jpg' };
    await writeFile(file.path, 'input');
    const events: ConversionEvent[] = [];
    let calls = 0;
    const batch = new BatchService(
      (event) => events.push(event),
      async (_exe, args) => {
        calls++;
        await writeFile(args[1], calls === 1 ? 'larger output' : 'jxl');
      }
    );
    await batch.run([file], {
      ...settings,
      appendNames: true,
      jpegFallback: true,
      forceVardct: true,
      distance: 1
    });
    const result = events.find((event) => event.type === 'file' && event.status === 'success');
    expect(result).toMatchObject({ message: 'Converted using lossless JPEG fallback.' });
    if (result?.type !== 'file' || !result.outputPath) throw new Error('Missing result');
    expect(basename(result.outputPath)).toContain('[JPEG transcode');
    expect(await readFile(file.path, 'utf8')).toBe('input');
  });
  it.each([
    ['larger output', 'also larger'],
    ['equal', 'equal']
  ])(
    'keeps the JPEG and discards output when neither conversion is smaller',
    async (first, fallback) => {
      const file = { ...input('photo.jpg'), extension: '.jpg' };
      await writeFile(file.path, 'input');
      await writeFile(join(directory, 'photo.jxl'), 'existing output');
      const events: ConversionEvent[] = [];
      let calls = 0;
      const batch = new BatchService(
        (event) => events.push(event),
        async (_exe, args) => {
          await writeFile(args[1], ++calls === 1 ? first : fallback);
        }
      );
      await batch.run([file], {
        ...settings,
        existingAction: 'overwrite',
        originalAction: 'delete',
        jpegFallback: true,
        forceVardct: true,
        distance: 1
      });
      expect(calls).toBe(2);
      expect(
        events.find((event) => event.type === 'file' && event.status === 'error')
      ).toMatchObject({
        message: expect.stringContaining('Neither JPEG conversion produced a smaller file')
      });
      expect(
        events.find((event) => event.type === 'file' && event.status === 'error')
      ).toMatchObject({
        message: expect.stringContaining('Try a higher distance')
      });
      expect(await readFile(file.path, 'utf8')).toBe('input');
      expect(await readFile(join(directory, 'photo.jxl'), 'utf8')).toBe('existing output');
      expect((await readdir(directory)).filter((name) => name.endsWith('.jxl'))).toEqual([
        'photo.jxl'
      ]);
    }
  );
  it('renames new output while preserving the existing file', async () => {
    await writeFile(join(directory, 'photo.jxl'), 'original');
    const plans = await planOutputs([input('photo.png')], {
      ...settings,
      existingAction: 'rename-new'
    });
    expect(basename(plans[0].destination)).toBe('photo (1).jxl');
    expect(await readFile(join(directory, 'photo.jxl'), 'utf8')).toBe('original');
  });
  it('leaves existing output intact and cleans partial files after an encoder failure', async () => {
    const file = input('photo.png');
    await writeFile(file.path, 'input');
    await writeFile(join(directory, 'photo.jxl'), 'original');
    const events: ConversionEvent[] = [];
    const batch = new BatchService(
      (event) => events.push(event),
      async (_exe, args) => {
        await writeFile(args[1], 'partial');
        throw new Error('encoder failed');
      }
    );
    await batch.run([file], settings);
    expect(await readFile(join(directory, 'photo.jxl'), 'utf8')).toBe('original');
    expect((await readdir(directory)).some((file) => file.includes('.tmp.'))).toBe(false);
    expect(events.at(-1)).toMatchObject({ type: 'finished', summary: { failed: 1, succeeded: 0 } });
  });
  it('does not publish when the source changes during encoding', async () => {
    const file = input('changing.png');
    await writeFile(file.path, 'before');
    const events: ConversionEvent[] = [];
    const batch = new BatchService(
      (event) => events.push(event),
      async (_exe, args) => {
        await writeFile(args[1], 'encoded');
        await writeFile(file.path, 'after change');
      }
    );
    await batch.run([file], settings);
    expect(events.at(-1)).toMatchObject({ type: 'finished', summary: { failed: 1, succeeded: 0 } });
    expect(await readFile(file.path, 'utf8')).toBe('after change');
    await expect(readFile(join(directory, 'changing.jxl'))).rejects.toMatchObject({
      code: 'ENOENT'
    });
  });
  it('backs up old output with a JXL extension only after successful encoding', async () => {
    const file = input('photo.png');
    await writeFile(file.path, 'input');
    await writeFile(join(directory, 'photo.jxl'), 'original');
    const batch = new BatchService(
      () => {},
      async (_exe, args) => {
        await writeFile(args[1], 'new');
      }
    );
    await batch.run([file], {
      ...settings,
      cjxlPath: resolve('bin/cjxl.exe'),
      existingAction: 'rename-old'
    });
    expect(await readFile(join(directory, 'photo.old.jxl'), 'utf8')).toBe('original');
    expect(await readFile(join(directory, 'photo.jxl'), 'utf8')).toBe('new');
  });
  it('does not place a backup at another queued output path', async () => {
    await writeFile(join(directory, 'photo.jxl'), 'original');
    const plans = await planOutputs([input('photo.png'), input('photo.old.png')], {
      ...settings,
      existingAction: 'rename-old'
    });
    expect(plans[0].backup).not.toBe(plans[1].destination);
  });
  it('honors the parallel limit and rejects overlapping batches', async () => {
    const files = [input('a.png'), input('b.png'), input('c.png')];
    for (const file of files) await writeFile(file.path, 'input');
    let active = 0;
    let maximum = 0;
    const batch = new BatchService(
      () => {},
      async (_exe, args) => {
        maximum = Math.max(maximum, ++active);
        await new Promise((resolve) => setTimeout(resolve, 15));
        await writeFile(args[1], 'output');
        active--;
      }
    );
    const first = batch.run(files, { ...settings, maxJobs: 2, encoderThreads: 2 });
    await expect(batch.run(files, settings)).rejects.toThrow('already running');
    await first;
    expect(maximum).toBe(2);
    expect(batch.running).toBe(false);
  });
  it('uses the CPU recommendation instead of the saved manual job limit in automatic mode', async () => {
    const files = [input('auto-a.png'), input('auto-b.png'), input('auto-c.png')];
    for (const file of files) await writeFile(file.path, 'input');
    const memoryWorkers = Math.max(
      1,
      Math.floor(
        (freemem() - settings.minFreeMemoryMiB * 1024 ** 2) /
          (settings.estimatedJobMemoryMiB * 1024 ** 2)
      )
    );
    const jobLimit = Math.min(
      recommendedJobCount(availableParallelism()),
      files.length,
      memoryWorkers
    );
    let active = 0;
    let maximum = 0;
    const threadFlags: string[] = [];
    const batch = new BatchService(
      () => {},
      async (_exe, args) => {
        maximum = Math.max(maximum, ++active);
        threadFlags.push(args.find((arg) => arg.startsWith('--num_threads='))!);
        await new Promise((resolve) => setTimeout(resolve, 20));
        await writeFile(args[1], 'output');
        active--;
      }
    );
    await batch.run(files, { ...settings, maxJobs: 1, encoderThreads: 'auto' });
    expect(maximum).toBe(jobLimit);
    expect(
      threadFlags.every(
        (flag) =>
          flag === `--num_threads=${balancedEncoderThreads(availableParallelism(), jobLimit)}`
      )
    ).toBe(true);
  });
  it.each([0, 2, 8])(
    'passes the requested %i encoder worker threads to each job',
    async (encoderThreads) => {
      const file = input(`threads-${encoderThreads}.png`);
      await writeFile(file.path, 'input');
      const calls: string[][] = [];
      const batch = new BatchService(
        () => {},
        async (_exe, args) => {
          calls.push(args);
          await writeFile(args[1], 'output');
        }
      );
      await batch.run([file], { ...settings, maxJobs: 1, encoderThreads });
      expect(calls).toHaveLength(1);
      expect(calls[0]).toContain(`--num_threads=${encoderThreads}`);
    }
  );
  it('cancels only active jobs, without replacing existing output', async () => {
    const file = input('photo.png');
    await writeFile(file.path, 'input');
    await writeFile(join(directory, 'photo.jxl'), 'original');
    const events: ConversionEvent[] = [];
    let began!: () => void;
    const started = new Promise<void>((resolve) => {
      began = resolve;
    });
    const batch = new BatchService(
      (event) => events.push(event),
      async (_exe, _args, signal) => {
        began();
        await new Promise<void>((_resolve, reject) =>
          signal.addEventListener('abort', () => reject(new ConversionCancelled()), { once: true })
        );
      }
    );
    const pending = batch.run([file], settings);
    await started;
    batch.cancel();
    await pending;
    expect(await readFile(join(directory, 'photo.jxl'), 'utf8')).toBe('original');
    expect(events.at(-1)).toMatchObject({
      type: 'finished',
      summary: { cancelled: true, succeeded: 0 }
    });
  });
});
