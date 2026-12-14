import { describe, expect, it, vi } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { runTool } from '../src/main/conversion/encoder';
import * as encoder from '../src/main/conversion/encoder';
import { assertExrColorOutput, type ExrLinearColor } from '../src/main/conversion/exr-color';
import { SourceSnapshot } from '../src/main/conversion/source-identity';
import { FileCatalog } from '../src/main/files/catalog';
import { renderColorPreviews } from '../src/main/previews/render-color-previews';
import { inspectColorReview } from '../src/main/previews/color-review';
import { defaultSettings } from '../src/shared/settings';
import { removeTestDirectory } from './helpers/temp';

const tool = resolve('bin/oiiotool.exe');
const decoder = resolve('bin/imagemagick/magick.exe');
const exrAssumptions: ExrLinearColor[] = ['linear-srgb', 'acescg', 'linear-rec2020', 'linear-p3'];
/** Inspect the actual encoded candidates while their disposable files still exist. */
function inspectEncodedCandidates(expected: ExrLinearColor[]) {
  const execute = runTool;
  const verified: ExrLinearColor[] = [];
  const spy = vi
    .spyOn(encoder, 'runTool')
    .mockImplementation(async (executable, args, signal, timeout) => {
      const result = await execute(executable, args, signal, timeout);
      if (/cjxl\.exe$/i.test(executable) && /candidate\.jxl$/i.test(args[1] ?? '')) {
        const color = expected[verified.length];
        expect(color).toBeDefined();
        const inspected = await execute(resolve('bin/jxlinfo.exe'), ['-v', args[1]], signal);
        assertExrColorOutput(inspected.stdout + inspected.stderr, color);
        verified.push(color);
      }
      return result;
    });
  return { verified, restore: () => spy.mockRestore() };
}
it.skipIf(!process.env.IFF_TEST_SAMPLE || !existsSync(tool))(
  'previews a supplied IFF without changing its source bytes',
  async () => {
    const path = process.env.IFF_TEST_SAMPLE!;
    const [file] = await new FileCatalog().add([path]);
    const before = await SourceSnapshot.capture(path, AbortSignal.timeout(120000));
    try {
      const previews = await renderColorPreviews(
        file,
        { ...defaultSettings(), cjxlPath: resolve('bin/cjxl.exe'), effort: 1 },
        decoder,
        AbortSignal.timeout(120000)
      );
      expect(previews.map((entry) => entry.interpretation)).toEqual([
        'srgb',
        'linear-srgb',
        'acescg'
      ]);
      for (const entry of previews) {
        expect(entry.previewError).toBeUndefined();
        expect(entry.preview).not.toBeNull();
      }
      await before.assertUnchanged(AbortSignal.timeout(120000));
    } finally {
      await before.close();
    }
  },
  180000
);
function exrFixture(color?: number[]): Buffer {
  const z = (value: string) => Buffer.from(`${value}\0`);
  const i32 = (value: number) => {
    const data = Buffer.alloc(4);
    data.writeInt32LE(value);
    return data;
  };
  const f32 = (value: number) => {
    const data = Buffer.alloc(4);
    data.writeFloatLE(value);
    return data;
  };
  const attr = (name: string, type: string, data: Buffer) =>
    Buffer.concat([z(name), z(type), i32(data.length), data]);
  const box = Buffer.concat([i32(0), i32(0), i32(1), i32(1)]);
  const header = Buffer.concat([
    Buffer.from([0x76, 0x2f, 0x31, 0x01, 2, 0, 0, 0]),
    attr(
      'channels',
      'chlist',
      Buffer.concat([
        ...['B', 'G', 'R'].map((name) =>
          Buffer.concat([z(name), i32(2), Buffer.alloc(4), i32(1), i32(1)])
        ),
        Buffer.alloc(1)
      ])
    ),
    attr('compression', 'compression', Buffer.from([0])),
    attr('dataWindow', 'box2i', box),
    attr('displayWindow', 'box2i', box),
    attr('lineOrder', 'lineOrder', Buffer.from([0])),
    attr('pixelAspectRatio', 'float', f32(1)),
    attr('screenWindowCenter', 'v2f', Buffer.concat([f32(0), f32(0)])),
    attr('screenWindowWidth', 'float', f32(1)),
    ...(color ? [attr('chromaticities', 'chromaticities', Buffer.concat(color.map(f32)))] : []),
    Buffer.alloc(1)
  ]);
  const rows = [0, 1].map((row) =>
    Buffer.concat([i32(row), i32(24), ...[0.25, 0.25, 0.5, 0.5, 0.75, 0.75].map(f32)])
  );
  const offsets = Buffer.alloc(16);
  offsets.writeBigUInt64LE(BigInt(header.length + 16));
  offsets.writeBigUInt64LE(BigInt(header.length + 16 + rows[0].length), 8);
  return Buffer.concat([header, offsets, ...rows]);
}
describe.skipIf(process.platform !== 'win32' || !existsSync(tool))(
  'actual color choice previews',
  () => {
    it('previews large EXRs with float color and nonopaque alpha', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-color-choice-test-'));
      const candidates = inspectEncodedCandidates([...exrAssumptions, ...exrAssumptions]);
      try {
        const path = join(directory, 'large.exr');
        await runTool(
          tool,
          [
            '--threads',
            '1',
            '--cache',
            '128',
            '--create',
            '4160x4160',
            '4',
            '--fill:color=0.25,0.5,0.75,1',
            '4160x4160+0+0',
            '-d',
            'float',
            '-o',
            path
          ],
          AbortSignal.timeout(30000)
        );
        const before = await readFile(path);
        const [file] = await new FileCatalog().add([path]);
        const settings = { ...defaultSettings(), cjxlPath: resolve('bin/cjxl.exe'), effort: 1 };
        const previews = await renderColorPreviews(
          file,
          settings,
          decoder,
          AbortSignal.timeout(90000)
        );
        expect(previews.map((entry) => entry.interpretation)).toEqual(exrAssumptions);
        for (const entry of previews) {
          expect(entry.previewError).toBeUndefined();
          expect(entry.preview).toMatchObject({ width: 192, height: 192 });
          expect(entry.previewNote).toContain('4160×4160');
        }
        expect(await readFile(path)).toEqual(before);
        const bad = join(directory, 'alpha.exr');
        await runTool(
          tool,
          [
            '--threads',
            '1',
            '--cache',
            '128',
            path,
            '--fill:color=0.25,0.5,0.75,0',
            '1x1+0+0',
            '-d',
            'float',
            '-o',
            bad
          ],
          AbortSignal.timeout(30000)
        );
        const beforeAlpha = await readFile(bad);
        const [badFile] = await new FileCatalog().add([bad]);
        const failed = await renderColorPreviews(
          badFile,
          settings,
          decoder,
          AbortSignal.timeout(90000)
        );
        expect(failed.map((entry) => entry.interpretation)).toEqual(exrAssumptions);
        for (const entry of failed) {
          expect(entry.previewError).toBeUndefined();
          expect(entry.preview).not.toBeNull();
          expect(entry.sourceIdentity).toBeDefined();
        }
        expect(candidates.verified).toEqual([...exrAssumptions, ...exrAssumptions]);
        expect(await readFile(path)).toEqual(before);
        expect(await readFile(bad)).toEqual(beforeAlpha);
      } finally {
        candidates.restore();
        await removeTestDirectory(directory);
      }
    }, 180000);
    it('supports 8192×8192 Maya IFF through labeled scaled JXL candidates', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-color-choice-test-'));
      try {
        const path = join(directory, 'large.iff');
        await runTool(
          tool,
          [
            '--threads',
            '1',
            '--cache',
            '128',
            '--create',
            '8192x8192',
            '3',
            '--fill:color=0.25,0.5,0.75',
            '8192x8192+0+0',
            '-d',
            'uint16',
            '-o',
            path
          ],
          AbortSignal.timeout(30000)
        );
        const before = await readFile(path);
        const [file] = await new FileCatalog().add([path]);
        const previews = await renderColorPreviews(
          file,
          { ...defaultSettings(), cjxlPath: resolve('bin/cjxl.exe'), effort: 1 },
          decoder,
          AbortSignal.timeout(90000)
        );
        expect(previews).toHaveLength(3);
        for (const entry of previews) {
          expect(entry.previewError).toBeUndefined();
          expect(entry.preview).toMatchObject({ width: 1024, height: 1024 });
          expect(
            Buffer.from(entry.preview!.dataUrl.split(',')[1], 'base64').length
          ).toBeLessThanOrEqual(8 * 1024 * 1024);
          expect(entry.previewNote).toContain('8192×8192');
          expect(entry.previewNote).toContain('1024×1024 before JXL encoding');
          expect(entry.sourceIdentity).toMatchObject({ size: before.length });
        }
        expect(await readFile(path)).toEqual(before);
      } finally {
        await removeTestDirectory(directory);
      }
    }, 120000);
    it('allows detailed IFF comparison PNGs above the thumbnail byte limit', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-color-choice-test-'));
      const signal = AbortSignal.timeout(60000);
      try {
        const raster = join(directory, 'noise.png');
        const path = join(directory, 'noise.iff');
        await runTool(
          decoder,
          [
            '-size',
            '1024x512',
            '-seed',
            '1',
            'xc:gray',
            '+noise',
            'Random',
            '-depth',
            '8',
            `PNG24:${raster}`
          ],
          signal
        );
        await runTool(tool, ['--noautocc', raster, '-d', 'uint8', '-o', path], signal);
        const before = await readFile(path);
        const [file] = await new FileCatalog().add([path]);
        const previews = await renderColorPreviews(
          file,
          { ...defaultSettings(), cjxlPath: resolve('bin/cjxl.exe'), effort: 1, distance: 0 },
          decoder,
          signal
        );
        expect(previews).toHaveLength(3);
        for (const entry of previews) {
          expect(entry.previewError).toBeUndefined();
          expect(entry.preview).toMatchObject({ width: 1024, height: 512 });
          const bytes = Buffer.from(entry.preview!.dataUrl.split(',')[1], 'base64');
          expect(bytes.length).toBeGreaterThan(256 * 1024);
          expect(bytes.length).toBeLessThanOrEqual(8 * 1024 * 1024);
        }
        expect(await readFile(path)).toEqual(before);
      } finally {
        await removeTestDirectory(directory);
      }
    }, 90000);
    it.each(['exr', 'iff'])(
      'discards generated %s candidates if the source changes before the response',
      async (extension) => {
        const directory = await mkdtemp(join(tmpdir(), 'jxl-color-choice-test-'));
        const signal = AbortSignal.timeout(30000);
        const assertUnchanged = SourceSnapshot.prototype.assertUnchanged;
        const check = vi
          .spyOn(SourceSnapshot.prototype, 'assertUnchanged')
          .mockImplementation(async function (this: SourceSnapshot, signal) {
            await writeFile(this.path, 'external replacement');
            return assertUnchanged.call(this, signal);
          });
        try {
          const path = join(directory, `source.${extension}`);
          if (extension === 'exr') await writeFile(path, exrFixture());
          else await runTool(tool, ['--create', '512x256', '3', '-d', 'uint8', '-o', path], signal);
          const [file] = await new FileCatalog().add([path]);
          const previews = await renderColorPreviews(
            file,
            { ...defaultSettings(), cjxlPath: resolve('bin/cjxl.exe'), effort: 1 },
            decoder,
            signal
          );
          expect(previews).toEqual(
            (extension === 'exr' ? exrAssumptions : ['srgb', 'linear-srgb', 'acescg']).map(
              (interpretation) => ({
                interpretation,
                preview: null,
                previewError:
                  'The source changed while its color preview was generated. Add the file again.'
              })
            )
          );
        } finally {
          check.mockRestore();
          await removeTestDirectory(directory);
        }
      },
      30000
    );
    it('uses metadata for tagged EXR and offers an assumption only for untagged EXR', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-color-choice-test-'));
      const signal = AbortSignal.timeout(30000);
      const candidates = inspectEncodedCandidates(['linear-srgb', ...exrAssumptions]);
      try {
        for (const tagged of [true, false]) {
          const path = join(directory, `${tagged}.exr`);
          const before = exrFixture(
            tagged ? [0.64, 0.33, 0.3, 0.6, 0.15, 0.06, 0.3127, 0.329] : undefined
          );
          await writeFile(path, before);
          const [file] = await new FileCatalog().add([path]);
          expect(await inspectColorReview(file, decoder, signal)).toBe(
            tagged ? undefined : 'exr-missing-color'
          );
          const previews = await renderColorPreviews(
            file,
            { ...defaultSettings(), cjxlPath: resolve('bin/cjxl.exe'), effort: 1 },
            decoder,
            signal
          );
          expect(previews.map((entry) => entry.interpretation)).toEqual(
            tagged ? ['require-metadata'] : exrAssumptions
          );
          for (const entry of previews) {
            expect(entry.previewError).toBeUndefined();
            expect(entry.sourceIdentity).toMatchObject({
              size: before.length,
              sha256: expect.stringMatching(/^[a-f0-9]{64}$/)
            });
            expect(entry.preview).toMatchObject({ width: 2, height: 2 });
          }
          expect(await readFile(path)).toEqual(before);
        }
        expect(candidates.verified).toEqual(['linear-srgb', ...exrAssumptions]);
      } finally {
        candidates.restore();
        await removeTestDirectory(directory);
      }
    }, 30000);
    it('does not offer a successful candidate or review action for incompatible EXR metadata', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-color-choice-test-'));
      const signal = AbortSignal.timeout(30000);
      try {
        const path = join(directory, 'wide.exr');
        await writeFile(path, exrFixture([0.7, 0.33, 0.3, 0.6, 0.15, 0.06, 0.3127, 0.329]));
        const [file] = await new FileCatalog().add([path]);
        expect(await inspectColorReview(file, decoder, signal)).toBeUndefined();
        const previews = await renderColorPreviews(
          file,
          { ...defaultSettings(), cjxlPath: resolve('bin/cjxl.exe') },
          decoder,
          signal
        );
        expect(previews.every((entry) => !entry.preview && !!entry.previewError)).toBe(true);
      } finally {
        await removeTestDirectory(directory);
      }
    });
    it.each([
      [16, 16, 16, 16],
      [768, 384, 768, 384],
      [2048, 1024, 1024, 512],
      [1024, 2048, 512, 1024]
    ])(
      'renders %i×%i IFF color alternatives at %i×%i without changing source or color',
      async (width, height, previewWidth, previewHeight) => {
        const directory = await mkdtemp(join(tmpdir(), 'jxl-color-choice-test-'));
        const signal = AbortSignal.timeout(30000);
        try {
          const path = join(directory, 'source.iff');
          await runTool(
            tool,
            [
              '--create',
              `${width}x${height}`,
              '3',
              '--fill:color=0.25,0.25,0.25',
              `${width}x${height}+0+0`,
              '-d',
              'uint8',
              '-o',
              path
            ],
            signal
          );
          const before = await readFile(path);
          const [file] = await new FileCatalog().add([path]);
          expect(await inspectColorReview(file, decoder, signal)).toBe('iff-unknown-color');
          const previews = await renderColorPreviews(
            file,
            { ...defaultSettings(), cjxlPath: resolve('bin/cjxl.exe'), effort: 1, distance: 0 },
            decoder,
            signal
          );
          expect(previews.map((entry) => entry.interpretation)).toEqual([
            'srgb',
            'linear-srgb',
            'acescg'
          ]);
          const means: number[] = [];
          for (const entry of previews) {
            expect(entry.previewError).toBeUndefined();
            expect(entry.preview).toMatchObject({ width: previewWidth, height: previewHeight });
            expect(entry.sourceIdentity).toMatchObject({
              size: before.length,
              sha256: expect.stringMatching(/^[a-f0-9]{64}$/)
            });
            const bytes = Buffer.from(entry.preview!.dataUrl.split(',')[1], 'base64');
            expect(bytes.length).toBeLessThanOrEqual(8 * 1024 * 1024);
            const png = join(directory, `${entry.interpretation}.png`);
            await writeFile(png, bytes);
            means.push(
              Number(
                (await runTool(decoder, [png, '-format', '%[fx:mean.r]', 'info:'], signal)).stdout
              )
            );
          }
          expect(means[0]).toBeCloseTo(0.25, 1);
          expect(means[1]).toBeGreaterThan(means[0] + 0.15);
          expect(means[2]).toBeCloseTo(means[1], 1);
          expect(await readFile(path)).toEqual(before);
        } finally {
          await removeTestDirectory(directory);
        }
      },
      30000
    );
  }
);
