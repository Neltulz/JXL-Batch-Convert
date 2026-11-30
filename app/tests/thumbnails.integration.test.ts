import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { renderThumbnail } from '../src/main/previews/render-thumbnail';
import { FileCatalog } from '../src/main/files/catalog';
import { runTool } from '../src/main/conversion/encoder';
import { hdrPng, solidColorPng } from './helpers/png';
import { inspectPreviewColor } from '../src/main/previews/color-metadata';
import { readPngMetadata } from '../src/main/conversion/png-metadata';
import { removeTestDirectory } from './helpers/temp';
const decoder = resolve('bin/imagemagick/magick.exe');
const signal = new AbortController().signal;
describe.skipIf(process.platform !== 'win32' || !existsSync(decoder))('real thumbnails', () => {
  it.each([
    { format: 'avif', depth: 10, transfer: 16 },
    { format: 'avif', depth: 12, transfer: 18 },
    { format: 'png', depth: 16, transfer: 16 },
    { format: 'jxl', depth: 16, transfer: 18 },
    { format: 'jxl', depth: 16, transfer: 16, modular: true }
  ])(
    'tone maps $depth-bit $format transfer=$transfer like a native SDR reference',
    async ({ format, depth, transfer, modular }) => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-tone-map-test-'));
      try {
        const bin = resolve('bin');
        const source = join(directory, 'color.png');
        await writeFile(source, solidColorPng(transfer, [0.55, 0.4, 0.25], 16, 0.5));
        let input = source;
        let referenceInput = source;
        if (format === 'avif') {
          input = join(directory, 'color.avif');
          referenceInput = join(directory, 'decoded.png');
          await runTool(
            join(bin, 'avifenc.exe'),
            [
              '--depth',
              String(depth),
              '--yuv',
              '444',
              '--cicp',
              `9/${transfer}/9`,
              '--speed',
              '10',
              '--qcolor',
              '100',
              '--qalpha',
              '100',
              '--',
              source,
              input
            ],
            signal
          );
          await runTool(
            join(bin, 'avifdec.exe'),
            ['--depth', '16', '--', input, referenceInput],
            signal
          );
        }
        const referenceJxl = join(directory, 'reference.jxl');
        await runTool(
          join(bin, 'cjxl.exe'),
          [referenceInput, referenceJxl, '--distance=0.01', '--modular=0', '--effort=1'],
          signal
        );
        if (format === 'jxl') input = referenceJxl;
        if (modular) {
          input = join(directory, 'lossless-source.jxl');
          await runTool(
            join(bin, 'cjxl.exe'),
            [source, input, '--distance=0', '--effort=1'],
            signal
          );
        }
        const original = await readFile(input);
        const [file] = await new FileCatalog().add([input]);
        expect(await inspectPreviewColor(file, decoder, signal)).toMatchObject({
          depth,
          transfer,
          primaries: 9
        });
        const preview = await renderThumbnail(file, decoder, signal);
        const actual = join(directory, 'actual.png');
        await writeFile(actual, Buffer.from(preview.dataUrl.split(',')[1], 'base64'));
        const expected = join(directory, 'expected.png');
        await runTool(
          join(bin, 'djxl.exe'),
          [
            referenceJxl,
            expected,
            '--display_nits=203',
            '--color_space=RGB_D65_SRG_Rel_SRG',
            '--bits_per_sample=8'
          ],
          signal
        );
        const actualRaw = join(directory, 'actual.rgba');
        const expectedRaw = join(directory, 'expected.rgba');
        await runTool(decoder, [actual, '-depth', '8', `RGBA:${actualRaw}`], signal);
        await runTool(decoder, [expected, '-depth', '8', `RGBA:${expectedRaw}`], signal);
        const a = await readFile(actualRaw);
        const e = await readFile(expectedRaw);
        expect(a.length).toBe(e.length);
        expect(
          Math.max(...a.map((value, index) => Math.abs(value - e[index]))),
          `${format}: actual=${[...a.subarray(0, 4)]} reference=${[...e.subarray(0, 4)]}`
        ).toBeLessThanOrEqual(format === 'avif' ? 5 : 2);
        expect(a[3]).toBeGreaterThanOrEqual(126);
        expect(a[3]).toBeLessThanOrEqual(129);
        expect((await readPngMetadata(actual)).transfer).toBeUndefined();
        expect(await readFile(input)).toEqual(original);
      } finally {
        await removeTestDirectory(directory);
      }
    },
    30000
  );
  it.each([8, 16])(
    'preserves SDR mid-gray at %s bits instead of tone mapping it',
    async (depth) => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-sdr-preview-test-'));
      try {
        const source = join(directory, 'sdr.png');
        await writeFile(source, solidColorPng(13, [0.5, 0.5, 0.5], depth));
        const [file] = await new FileCatalog().add([source]);
        const preview = await renderThumbnail(file, decoder, signal);
        const output = join(directory, 'preview.png');
        await writeFile(output, Buffer.from(preview.dataUrl.split(',')[1], 'base64'));
        const raw = join(directory, 'preview.rgb');
        await runTool(decoder, [output, '-depth', '8', `RGB:${raw}`], signal);
        expect(Math.abs((await readFile(raw))[0] - 128)).toBeLessThanOrEqual(1);
      } finally {
        await removeTestDirectory(directory);
      }
    }
  );
  it.each(['png', 'avif', 'jxl', 'tiff'])(
    'creates a bounded PNG preview for %s without changing the input',
    async (extension) => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-preview-codec-test-'));
      try {
        const source = join(directory, 'source.png');
        await writeFile(source, hdrPng(16, true));
        const input = join(directory, `image.${extension}`);
        await runTool(decoder, [source, '-resize', '640x320!', input], signal);
        const original = await readFile(input);
        const [file] = await new FileCatalog().add([input]);
        const preview = await renderThumbnail(file, decoder, signal);
        expect(preview.width).toBe(192);
        expect(preview.height).toBe(96);
        expect(preview.dataUrl).toMatch(/^data:image\/png;base64,/);
        const png = Buffer.from(preview.dataUrl.split(',')[1], 'base64');
        expect(png[24]).toBe(8);
        expect(await readFile(input)).toEqual(original);
      } finally {
        await removeTestDirectory(directory);
      }
    },
    20000
  );
});
