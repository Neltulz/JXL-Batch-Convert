import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { FileCatalog } from '../src/main/files/catalog';
import { BatchService } from '../src/main/conversion/batch';
import { prepareRaster } from '../src/main/conversion/raster';
import { runTool } from '../src/main/conversion/encoder';
import { applyPreset, defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { hdrPng, pngSamples } from './helpers/png';
import { removeTestDirectory } from './helpers/temp';

const bin = resolve('bin');
const magick = join(bin, 'imagemagick/magick.exe');
const cjxl = join(bin, 'cjxl.exe');
const djxl = join(bin, 'djxl.exe');
const tools = { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') };
const signal = new AbortController().signal;
describe.skipIf(
  process.platform !== 'win32' || ![magick, cjxl, djxl, tools.inspector].every(existsSync)
)('native additional input formats', () => {
  it.each([
    'webp',
    'tiff',
    'bmp',
    'jp2',
    'psd',
    'tga',
    'ico',
    'pcx',
    'qoi',
    'xpm',
    'sgi',
    'pbm',
    'pgm',
    'ras',
    'dds'
  ])(
    'converts a real %s image to a verified 16-bit JXL',
    async (extension) => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-format-test-'));
      try {
        const source = join(directory, 'fixture.png');
        const input = join(directory, `image.${extension}`);
        await writeFile(source, hdrPng(13, false, 1));
        await runTool(magick, [source, '-depth', extension === 'tiff' ? '16' : '8', input], signal);
        const files = await new FileCatalog().add([input]);
        expect(files).toHaveLength(1);
        const events: ConversionEvent[] = [];
        const batch = new BatchService((event) => events.push(event), undefined, tools, magick);
        await batch.run(files, { ...defaultSettings(cjxl), effort: 1, appendNames: false });
        expect(events.at(-1), JSON.stringify(events)).toMatchObject({
          type: 'finished',
          summary: { succeeded: 1, failed: 0 }
        });
        const success = events.find((event) => event.type === 'file' && event.status === 'success');
        if (success?.type !== 'file' || !success.outputPath) throw new Error('Missing output path');
        if (extension === 'tiff')
          expect(basename(success.outputPath)).toBe('image [src-16bit].jxl');
        if (extension === 'ras') expect(basename(success.outputPath)).toBe('image.jxl');
        const info = await runTool(tools.inspector, ['-v', success.outputPath], signal);
        expect(info.stdout).toContain('16-bit');
      } finally {
        await removeTestDirectory(directory);
      }
    },
    30000
  );
  it('retains actual 16-bit TIFF samples and transparency in lossless conversion', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-tiff-test-'));
    let prepared: Awaited<ReturnType<typeof prepareRaster>> | undefined;
    try {
      const png = join(directory, 'source.png');
      const tiff = join(directory, 'source.tiff');
      await writeFile(png, hdrPng(13, true, 1));
      await runTool(magick, [png, '-depth', '16', tiff], signal);
      prepared = await prepareRaster(tiff, magick, 1, signal);
      const expected = pngSamples(await readFile(prepared.path));
      const files = await new FileCatalog().add([tiff]);
      const batch = new BatchService(() => {}, undefined, tools, magick);
      await batch.run(files, {
        ...applyPreset(defaultSettings(cjxl), 'lossless'),
        effort: 1,
        appendNames: false
      });
      const decoded = join(directory, 'decoded.png');
      await runTool(
        djxl,
        [join(directory, '_JXLBC_Output/source [src-16bit].jxl'), decoded, '--bits_per_sample=16'],
        signal
      );
      expect(pngSamples(await readFile(decoded))).toEqual(expected);
    } finally {
      await prepared?.cleanup();
      await removeTestDirectory(directory);
    }
  });
  it('re-encodes HDR JXL while preserving the source and its decoded samples', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-reencode-test-'));
    try {
      const png = join(directory, 'source.png');
      const input = join(directory, 'source.jxl');
      await writeFile(png, hdrPng(16));
      await runTool(cjxl, [png, input, '--distance=0', '--effort=1'], signal);
      const original = await readFile(input);
      const files = await new FileCatalog().add([input]);
      const events: ConversionEvent[] = [];
      await new BatchService((event) => events.push(event), undefined, tools).run(files, {
        ...applyPreset(defaultSettings(cjxl), 'lossless'),
        effort: 1,
        appendNames: false,
        outputMode: 'original'
      });
      expect(events.at(-1), JSON.stringify(events)).toMatchObject({
        type: 'finished',
        summary: { succeeded: 1, failed: 0 }
      });
      expect(await readFile(input)).toEqual(original);
      const output = join(directory, 'source [HDR-PQ src-16bit].jxl');
      const info = await runTool(tools.inspector, ['-v', output], signal);
      expect(info.stdout).toContain('Transfer function: PQ');
      expect(info.stdout).toContain('16-bit');
      const decoded = join(directory, 'decoded.png');
      await runTool(djxl, [output, decoded, '--bits_per_sample=16'], signal);
      expect(pngSamples(await readFile(decoded))).toEqual(pngSamples(await readFile(png)));
    } finally {
      await removeTestDirectory(directory);
    }
  });
});
