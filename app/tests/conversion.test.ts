import { removeTestDirectory } from './helpers/temp';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { randomUUID } from 'node:crypto';
import { BatchService } from '../src/main/conversion/batch';
import { encoderArguments } from '../src/main/conversion/arguments';
import { planOutputs } from '../src/main/conversion/output';
import { ConversionCancelled } from '../src/main/conversion/encoder';
import { defaultSettings } from '../src/shared/settings';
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
afterEach(async () => {
  await removeTestDirectory(directory);
});

describe('encoder arguments', () => {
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
    await batch.run([file], { ...settings, existingAction: 'rename-old' });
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
    const first = batch.run(files, { ...settings, maxJobs: 2 });
    await expect(batch.run(files, settings)).rejects.toThrow('already running');
    await first;
    expect(maximum).toBe(2);
    expect(batch.running).toBe(false);
  });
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
