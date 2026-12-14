import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { copyFile, mkdtemp, readFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { FileCatalog } from '../src/main/files/catalog';
import { BatchService } from '../src/main/conversion/batch';
import { inspectJxr, prepareJxr } from '../src/main/conversion/jxr';
import { inspectImageProperties } from '../src/main/conversion/image-properties';
import { runTool } from '../src/main/conversion/encoder';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { renderThumbnail } from '../src/main/previews/render-thumbnail';
import { removeTestDirectory } from './helpers/temp';
import { pngSamples } from './helpers/png';
import { readPngMetadata } from '../src/main/conversion/png-metadata';

const bin = resolve('bin');
const decoder = join(bin, 'jxr-decode.exe');
const magick = join(bin, 'imagemagick/magick.exe');
const tools = { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') };
const signal = new AbortController().signal;
describe.skipIf(process.platform !== 'win32' || !existsSync(decoder))(
  'JPEG XR native pipeline',
  () => {
    it.skipIf(!process.env.JXR_TEST_DIRECTORY)(
      'converts a real JXR folder with Default settings and verifies floating-point output',
      async () => {
        const { readdir } = await import('node:fs/promises');
        const sourceDirectory = process.env.JXR_TEST_DIRECTORY!;
        const directory = await mkdtemp(join(tmpdir(), 'jxl-jxr-real-'));
        try {
          const paths = (await readdir(sourceDirectory))
            .filter((name) => /\.jxr$/i.test(name))
            .map((name) => join(sourceDirectory, name));
          expect(paths.length).toBeGreaterThan(0);
          const files = await new FileCatalog().add(paths);
          const events: ConversionEvent[] = [];
          await new BatchService((e) => events.push(e), undefined, tools, magick).run(files, {
            ...defaultSettings(join(bin, 'cjxl.exe')),
            outputMode: 'specific',
            outputDir: directory,
            maxJobs: 2
          });
          expect(events.at(-1), JSON.stringify(events)).toMatchObject({
            type: 'finished',
            summary: { succeeded: files.length, failed: 0 }
          });
          const success = events.find((e) => e.type === 'file' && e.status === 'success');
          if (success?.type !== 'file' || !success.outputPath) throw new Error('Missing output.');
          const decoded = join(directory, 'check.pfm');
          await runTool(join(bin, 'djxl.exe'), [success.outputPath, decoded], signal);
          const data = await readFile(decoded);
          const header = data.toString('ascii', 0, 100).match(/^PF\s+\d+\s+\d+\s+(-?[\d.]+)\n/)!;
          let peak = 0,
            minimum = 0;
          for (let i = header[0].length; i < data.length; i += 4) {
            const value = Number(header[1]) < 0 ? data.readFloatLE(i) : data.readFloatBE(i);
            peak = Math.max(peak, value);
            minimum = Math.min(minimum, value);
          }
          expect(peak).toBeGreaterThan(1);
          expect(minimum).toBeLessThan(0);
          console.log(
            `Verified ${files.length} real JXR conversions; decoded range ${minimum} .. ${peak}.`
          );
          const preview = await renderThumbnail(files[0], magick, signal);
          expect(preview.width).toBeLessThanOrEqual(192);
        } finally {
          await removeTestDirectory(directory);
        }
      },
      180000
    );
    it.each(['sdr8', 'sdr16', 'hdr32', 'alpha', 'profile8'])(
      'retains decoded %s samples in Lossless mode',
      async (kind) => {
        const directory = await mkdtemp(join(tmpdir(), 'jxl-jxr-test-'));
        let prepared: Awaited<ReturnType<typeof prepareJxr>> | undefined;
        try {
          const input = join(directory, `${kind}.jxr`);
          await copyFile(resolve(`tests/fixtures/jxr/${kind}.jxr`), input);
          const info = await inspectJxr(input, decoder, signal);
          expect(info.bitDepth).toBe(kind === 'sdr16' ? 16 : kind === 'hdr32' ? 32 : 8);
          expect(info.linear).toBe(kind === 'hdr32');
          prepared = await prepareJxr(input, decoder, signal);
          if (kind === 'profile8') {
            expect(info.hasIcc).toBe(true);
            expect((await readPngMetadata(prepared.path)).hasIcc).toBe(true);
          }
          const files = await new FileCatalog().add([input]);
          const events: ConversionEvent[] = [];
          await new BatchService((e) => events.push(e), undefined, tools, magick).run(files, {
            ...defaultSettings(join(bin, 'cjxl.exe')),
            effort: 1,
            distance: 0,
            appendNames: false,
            outputMode: 'specific',
            outputDir: join(directory, 'output')
          });
          expect(events.at(-1), JSON.stringify(events)).toMatchObject({
            type: 'finished',
            summary: { succeeded: 1, failed: 0 }
          });
          const success = events.find((e) => e.type === 'file' && e.status === 'success');
          if (success?.type !== 'file' || !success.outputPath) throw new Error('Missing output.');
          const roundtrip = join(directory, kind === 'hdr32' ? 'roundtrip.pfm' : 'roundtrip.png');
          await runTool(
            join(bin, 'djxl.exe'),
            [success.outputPath, roundtrip, ...(kind === 'hdr32' ? [] : ['--bits_per_sample=16'])],
            signal
          );
          if (kind === 'hdr32') {
            const pixels = (b: Buffer) => {
              const header = b.toString('ascii', 0, 100).match(/^PF\s+\d+\s+\d+\s+(-?[\d.]+)\n/);
              if (!header) throw new Error('Invalid PFM header.');
              const data = b.subarray(header[0].length);
              return Array.from({ length: data.length / 4 }, (_, i) =>
                Number(header[1]) < 0 ? data.readFloatLE(i * 4) : data.readFloatBE(i * 4)
              );
            };
            // PFM header formatting differs between the WIC helper and djxl.
            expect(pixels(await readFile(roundtrip))).toEqual(
              pixels(await readFile(prepared.path))
            );
            await expect(
              inspectImageProperties(input, { imageDecoder: magick }, signal)
            ).resolves.toEqual({ bitDepth: 32, hdr: 'scRGB' });
          } else
            expect(pngSamples(await readFile(roundtrip))).toEqual(
              pngSamples(await readFile(prepared.path))
            );
          const preview = await renderThumbnail(files[0], magick, signal);
          expect(preview.width).toBe(4);
          expect(preview.height).toBe(2);
        } finally {
          await prepared?.cleanup();
          await removeTestDirectory(directory);
        }
      },
      30000
    );
    it('rejects integer output depth for floating-point sources and leaves the source unchanged', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-jxr-test-'));
      try {
        const input = join(directory, 'HDR.WDP');
        await copyFile(resolve('tests/fixtures/jxr/hdr32.jxr'), input);
        const before = await readFile(input);
        const events: ConversionEvent[] = [];
        await new BatchService((e) => events.push(e), undefined, tools, magick).run(
          await new FileCatalog().add([input]),
          {
            ...defaultSettings(join(bin, 'cjxl.exe')),
            outputBitDepth: 8,
            outputMode: 'specific',
            outputDir: directory
          }
        );
        expect(
          events.some(
            (e) =>
              e.type === 'file' &&
              e.status === 'error' &&
              e.message?.includes('requires Output bit depth Auto')
          )
        ).toBe(true);
        expect(await readFile(input)).toEqual(before);
      } finally {
        await removeTestDirectory(directory);
      }
    });
  }
);
