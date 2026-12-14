import { expect, it } from 'vitest';
import { randomUUID } from 'node:crypto';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, basename } from 'node:path';
import {
  applyFileEncodingOverrides,
  effectiveFileSettings,
  fileEncodingSettingsSchema
} from '../src/shared/file-encoding-settings';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent, InputFile } from '../src/shared/types';
import { BatchService } from '../src/main/conversion/batch';
import { outputPath, planOutputs } from '../src/main/conversion/output';
import { createSavedQueue, savedQueueSchema } from '../src/main/files/saved-queue';
import { QueueCheckpoint } from '../src/main/conversion/queue-checkpoint';
import { removeTestDirectory } from './helpers/temp';
import { identifyFile } from '../src/main/conversion/source-identity';

const input = (directory: string, name: string): InputFile => ({
  id: randomUUID(),
  path: join(directory, name),
  directory,
  name,
  extension: name.slice(name.lastIndexOf('.')),
  size: 5
});

it('inherits omitted fields and applies explicit zero without leaking between files', () => {
  const source = input('C:\\images', 'one.png');
  const settings = { ...defaultSettings(), distance: 2, effort: 7, outputBitDepth: 16 as const };
  const [chosen] = applyFileEncodingOverrides([source], {
    [source.id]: { distance: 0, effort: 1 }
  });
  expect(effectiveFileSettings(chosen, settings)).toMatchObject({
    distance: 0,
    effort: 1,
    outputBitDepth: 16
  });
  expect(effectiveFileSettings(source, settings)).toMatchObject({
    distance: 2,
    effort: 7,
    outputBitDepth: 16
  });
  expect(settings.distance).toBe(2);
  expect(fileEncodingSettingsSchema.parse({})).toEqual({});
  expect(basename(outputPath(chosen, { ...settings, outputMode: 'original' }))).toContain(
    '[d0 e1 out-16bit'
  );
  const [cleared] = applyFileEncodingOverrides([chosen], { [source.id]: {} });
  expect(effectiveFileSettings(cleared, settings)).toMatchObject({
    distance: 2,
    effort: 7,
    outputBitDepth: 16
  });
});

it('validates bounds, keys and requested IDs before conversion', () => {
  const source = input('C:\\images', 'one.png');
  for (const value of [
    { distance: -1 },
    { distance: Infinity },
    { effort: 1.5 },
    { effort: 12 },
    { outputBitDepth: 32 },
    { cjxlPath: 'arbitrary.exe' },
    { originalAction: 'delete' }
  ]) {
    expect(fileEncodingSettingsSchema.safeParse(value).success).toBe(false);
  }
  expect(() => applyFileEncodingOverrides([source], { [randomUUID()]: { effort: 1 } })).toThrow(
    'outside this queue'
  );
});

it('plans JPEG fallbacks from the effective file bit depth and distance', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-file-settings-plan-'));
  try {
    const source = input(directory, 'photo.jpg');
    await writeFile(source.path, 'input');
    const settings = {
      ...defaultSettings(),
      outputMode: 'original' as const,
      outputBitDepth: 16 as const,
      forceVardct: true,
      jpegFallback: true,
      distance: 0
    };
    const [chosen] = applyFileEncodingOverrides([source], {
      [source.id]: { outputBitDepth: 'auto', distance: 1 }
    });
    const [plan] = await planOutputs([chosen], settings);
    expect(plan.fallbackDestination).toContain('[JPEG transcode');
    expect(plan.destination).toContain('[d1 ');
    expect(plan.destination).not.toContain('out-16bit');
    const [plain] = await planOutputs([source], settings);
    expect(plain.fallbackDestination).toBeUndefined();
  } finally {
    await removeTestDirectory(directory);
  }
});

it('uses distinct per-file settings for encoder arguments and persists them', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-file-settings-run-'));
  try {
    const files = [input(directory, 'one.png'), input(directory, 'two.png')];
    for (const file of files) await writeFile(file.path, 'input');
    const selected = applyFileEncodingOverrides(files, {
      [files[0].id]: { distance: 0, effort: 1 }
    });
    selected[0].reviewedSourceIdentity = await identifyFile(
      selected[0].path,
      AbortSignal.timeout(12000)
    );
    const calls: string[][] = [];
    const events: ConversionEvent[] = [];
    const batch = new BatchService(
      (event) => events.push(event),
      async (_encoder, args) => {
        calls.push(args);
        await writeFile(args[1], 'jxl');
      }
    );
    batch.configureCheckpoint(join(directory, 'checkpoint.json'));
    const settings = {
      ...defaultSettings(),
      distance: 2,
      effort: 3,
      outputMode: 'original' as const,
      maxJobs: 1,
      encoderThreads: 1,
      originalAction: 'keep' as const
    };
    await batch.run(selected, settings);
    expect(calls[0]).toContain('--distance=0');
    expect(calls[0]).toContain('--effort=1');
    expect(calls[1]).toContain('--distance=2');
    expect(calls[1]).toContain('--effort=3');
    expect(events.at(-1)).toMatchObject({ type: 'finished', summary: { succeeded: 2, failed: 0 } });
    expect(await readFile(files[0].path, 'utf8')).toBe('input');
    expect(
      new QueueCheckpoint(join(directory, 'checkpoint.json')).read()?.files[0].encodingOverrides
    ).toEqual({ distance: 0, effort: 1 });
    const saved = savedQueueSchema.parse(await createSavedQueue(selected, settings));
    expect(saved.files[0].encodingOverrides).toEqual({ distance: 0, effort: 1 });
  } finally {
    await removeTestDirectory(directory);
  }
});
