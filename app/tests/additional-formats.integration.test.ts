import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { rasterCoders } from '../src/shared/formats';
import { BatchService } from '../src/main/conversion/batch';
import { FileCatalog } from '../src/main/files/catalog';
import { runTool } from '../src/main/conversion/encoder';
import { prepareRaster } from '../src/main/conversion/raster';
import { renderThumbnail } from '../src/main/previews/render-thumbnail';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { hdrPng, pngSamples } from './helpers/png';
import { removeTestDirectory } from './helpers/temp';
import { inspectImageProperties } from '../src/main/conversion/image-properties';

const bin = resolve('bin');
const magick = join(bin, 'imagemagick/magick.exe');
const cjxl = join(bin, 'cjxl.exe');
const djxl = join(bin, 'djxl.exe');
const tools = { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') };
const signal = new AbortController().signal;
describe.skipIf(process.platform !== 'win32' || ![magick, cjxl, djxl].every(existsSync))(
  'additional native raster inputs',
  () => {
    it.each([
      'ff',
      'farbfeld',
      'dcx',
      'pict',
      'pct',
      'six',
      'sixel',
      'wbmp',
      'otb',
      'mtv',
      'palm',
      'pdb',
      'cal',
      'cals',
      'mng',
      'rgb',
      'rgba',
      'bw',
      'sun'
    ])(
      'converts and previews %s without additional pixel loss in Lossless mode',
      async (extension) => {
        const directory = await mkdtemp(join(tmpdir(), 'jxl-additional-test-'));
        let prepared: Awaited<ReturnType<typeof prepareRaster>> | undefined;
        try {
          const source = join(directory, 'fixture.png');
          const input = join(directory, `input.${extension}`);
          await writeFile(source, hdrPng(13, ['ff', 'farbfeld'].includes(extension), 1));
          await runTool(
            magick,
            [
              source,
              '-depth',
              ['ff', 'farbfeld', 'rgb', 'rgba', 'sun'].includes(extension) ? '16' : '8',
              `${rasterCoders[extension]}:${input}`
            ],
            signal
          );
          const before = await readFile(input);
          prepared = await prepareRaster(input, magick, 1, signal);
          const files = await new FileCatalog().add([input]);
          expect(files).toHaveLength(1);
          const properties = await inspectImageProperties(input, { imageDecoder: magick }, signal);
          expect(properties.bitDepth).toBeGreaterThan(0);
          if (['ff', 'farbfeld', 'rgb', 'rgba'].includes(extension))
            expect(properties.bitDepth).toBe(16);
          if (extension === 'sun') expect(properties.bitDepth).toBe(8);
          const events: ConversionEvent[] = [];
          await new BatchService((event) => events.push(event), undefined, tools, magick).run(
            files,
            {
              ...defaultSettings(cjxl),
              distance: 0,
              effort: 1,
              outputMode: 'specific',
              outputDir: join(directory, 'output')
            }
          );
          expect(events.at(-1), JSON.stringify(events)).toMatchObject({
            type: 'finished',
            summary: { succeeded: 1, failed: 0 }
          });
          const success = events.find(
            (event) => event.type === 'file' && event.status === 'success'
          );
          if (success?.type !== 'file' || !success.outputPath) throw new Error('Missing output.');
          const decoded = join(directory, 'decoded.png');
          await runTool(djxl, [success.outputPath, decoded, '--bits_per_sample=16'], signal);
          expect(pngSamples(await readFile(decoded))).toEqual(
            pngSamples(await readFile(prepared.path))
          );
          if (['ff', 'farbfeld'].includes(extension))
            expect(pngSamples(await readFile(decoded))).toEqual(pngSamples(await readFile(source)));
          expect(await readFile(input)).toEqual(before);
          const preview = await renderThumbnail(files[0], magick, signal);
          expect(preview.width).toBeGreaterThan(0);
        } finally {
          await prepared?.cleanup();
          await removeTestDirectory(directory);
        }
      },
      30000
    );
    it.each(['dcx', 'mng'])(
      'rejects multiple frames in %s instead of discarding them',
      async (extension) => {
        const directory = await mkdtemp(join(tmpdir(), 'jxl-additional-test-'));
        try {
          const input = join(directory, `frames.${extension}`);
          await runTool(
            magick,
            ['-size', '2x2', 'xc:red', 'xc:blue', `${rasterCoders[extension]}:${input}`],
            signal
          );
          await expect(prepareRaster(input, magick, 1, signal)).rejects.toThrow(
            'no frames were discarded'
          );
        } finally {
          await removeTestDirectory(directory);
        }
      }
    );
  }
);
