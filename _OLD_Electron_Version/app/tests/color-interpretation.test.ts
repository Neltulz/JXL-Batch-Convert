import { expect, it } from 'vitest';
import { randomUUID } from 'node:crypto';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import {
  applyColorInterpretations,
  effectiveColorSettings,
  effectiveExrColorAssumption
} from '../src/shared/color-interpretation';
import { defaultSettings } from '../src/shared/settings';
import type { ColorInterpretation, ConversionEvent, InputFile } from '../src/shared/types';
import { outputPath } from '../src/main/conversion/output';
import { BatchService } from '../src/main/conversion/batch';
import { QueueCheckpoint } from '../src/main/conversion/queue-checkpoint';
import { createSavedQueue, savedQueueSchema } from '../src/main/files/saved-queue';
import { removeTestDirectory } from './helpers/temp';

function file(path: string, colorInterpretation?: ColorInterpretation): InputFile {
  return {
    id: randomUUID(),
    path,
    name: path.split(/[\\/]/).at(-1)!,
    directory: path.slice(0, Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'))),
    extension: path.slice(path.lastIndexOf('.')),
    size: 5,
    ...(colorInterpretation ? { colorInterpretation } : {})
  };
}

it('applies per-file choices over global defaults without changing another source', () => {
  const settings = { ...defaultSettings(), iffColor: 'srgb' as const, exrAssumeSrgb: true };
  const linear = file('C:\\in\\one.iff', 'linear-srgb');
  const inherited = file('C:\\in\\two.iff');
  const automatic = file('C:\\in\\three.exr', 'require-metadata');
  expect(effectiveColorSettings(linear, settings).iffColor).toBe('linear-srgb');
  expect(effectiveColorSettings(inherited, settings).iffColor).toBe('srgb');
  expect(effectiveColorSettings(automatic, settings).exrAssumeSrgb).toBe(false);
  expect(effectiveExrColorAssumption(automatic, settings)).toBe(false);
  expect(effectiveExrColorAssumption(file('C:\\in\\inherited.exr'), settings)).toBe('linear-srgb');
  expect(
    effectiveColorSettings(file('C:\\in\\one.iff', 'require-metadata'), settings).iffColor
  ).toBe('unknown');
  expect(
    effectiveColorSettings(file('C:\\in\\one.exr', 'linear-srgb'), defaultSettings()).exrAssumeSrgb
  ).toBe(true);
  expect(settings).toMatchObject({ iffColor: 'srgb', exrAssumeSrgb: true });
  expect(outputPath(linear, { ...settings, outputMode: 'original', appendNames: false })).toContain(
    '[LsRGB]'
  );
  expect(
    outputPath(inherited, { ...settings, outputMode: 'original', appendNames: false })
  ).toContain('[sRGB]');
});

it('rejects foreign IDs, unsupported EXR transfer curves, other formats and invalid choices', () => {
  const exr = file('C:\\in\\one.exr');
  expect(() => applyColorInterpretations([exr], { [randomUUID()]: 'linear-srgb' })).toThrow(
    'outside this queue'
  );
  expect(() => applyColorInterpretations([exr], { [exr.id]: 'srgb' })).toThrow('source format');
  for (const color of ['acescg', 'linear-rec2020', 'linear-p3'] as const) {
    expect(applyColorInterpretations([exr], { [exr.id]: color })[0].colorInterpretation).toBe(
      color
    );
    expect(effectiveExrColorAssumption(file(exr.path, color), defaultSettings())).toBe(color);
  }
  const iff = file('C:\\in\\one.iff');
  for (const color of ['linear-rec2020', 'linear-p3'] as const)
    expect(() => applyColorInterpretations([iff], { [iff.id]: color })).toThrow('source format');
  const png = file('C:\\in\\one.png');
  expect(() => applyColorInterpretations([png], { [png.id]: 'linear-srgb' })).toThrow(
    'source format'
  );
  expect(() =>
    applyColorInterpretations([exr], { [exr.id]: 'guess' as ColorInterpretation })
  ).toThrow();
  const [chosen] = applyColorInterpretations([exr], { [exr.id]: 'linear-srgb' });
  expect(chosen.colorInterpretation).toBe('linear-srgb');
  expect(exr.colorInterpretation).toBeUndefined();
});

it('continues a batch past color review and retains the unresolved original and retry issue', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-color-review-'));
  try {
    const iff = file(join(directory, 'unresolved.iff'));
    const png = file(join(directory, 'next.png'));
    for (const input of [iff, png]) await writeFile(input.path, 'input');
    const events: ConversionEvent[] = [];
    const encoded: string[] = [];
    const batch = new BatchService(
      (event) => events.push(event),
      async (_encoder, args) => {
        encoded.push(args[0]);
        await writeFile(args[1], 'jxl');
      }
    );
    const checkpoint = join(directory, 'checkpoint.json');
    batch.configureCheckpoint(checkpoint);
    await batch.run([iff, png], {
      ...defaultSettings(),
      outputMode: 'original',
      appendNames: false,
      originalAction: 'delete',
      protectOriginals: false,
      maxJobs: 1,
      encoderThreads: 1
    });
    expect(encoded).toEqual([png.path]);
    expect(events).toContainEqual(
      expect.objectContaining({
        type: 'file',
        fileId: iff.id,
        status: 'needs-review',
        reviewIssue: 'iff-unknown-color'
      })
    );
    expect(events.at(-1)).toMatchObject({
      type: 'finished',
      summary: { succeeded: 1, failed: 0, needsReview: 1, cancelled: false }
    });
    expect(await readFile(iff.path, 'utf8')).toBe('input');
    expect(new QueueCheckpoint(checkpoint).read()?.results?.[iff.id]).toMatchObject({
      status: 'needs-review',
      reviewIssue: 'iff-unknown-color'
    });
  } finally {
    await removeTestDirectory(directory);
  }
});

it.each(['linear-srgb', 'acescg', 'linear-rec2020', 'linear-p3'] as const)(
  'preserves %s EXR assumptions through saved queues and interrupted checkpoints',
  async (color) => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-color-persistence-'));
    try {
      const input = file(join(directory, 'chosen.exr'), color);
      await writeFile(input.path, 'input');
      const saved = savedQueueSchema.parse(await createSavedQueue([input], defaultSettings()));
      expect(saved.files[0].colorInterpretation).toBe(color);
      const checkpoint = new QueueCheckpoint(join(directory, 'checkpoint.json'));
      checkpoint.begin([input], defaultSettings());
      expect(checkpoint.read()?.files[0].colorInterpretation).toBe(color);
    } finally {
      await removeTestDirectory(directory);
    }
  }
);
