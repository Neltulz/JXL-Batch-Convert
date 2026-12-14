import { existsSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm, stat, utimes, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { expect, it, vi } from 'vitest';
import { BatchService } from '../src/main/conversion/batch';
import { runTool } from '../src/main/conversion/encoder';
import * as outputTimes from '../src/main/conversion/output-times';
import { FileCatalog } from '../src/main/files/catalog';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { pngChunk } from './helpers/png-color';

const bin = resolve('bin');
const available =
  process.platform === 'win32' &&
  ['cjxl.exe', 'jxlinfo.exe', 'djxl.exe', 'remove-original.exe', 'imagemagick/magick.exe'].every(
    (name) => existsSync(join(bin, name))
  );

it.skipIf(!available)(
  'retains supported PNG Exif metadata by default',
  async () => {
    const dir = await mkdtemp(join(tmpdir(), 'jxl-output-exif-'));
    try {
      const source = join(dir, 'input.png');
      const signal = new AbortController().signal;
      await runTool(
        join(bin, 'imagemagick/magick.exe'),
        ['-size', '8x8', 'xc:red', `PNG24:${source}`],
        signal
      );
      const png = await readFile(source);
      const exif = Buffer.alloc(26);
      exif.write('II');
      exif.writeUInt16LE(42, 2);
      exif.writeUInt32LE(8, 4);
      exif.writeUInt16LE(1, 8);
      exif.writeUInt16LE(0x0112, 10);
      exif.writeUInt16LE(3, 12);
      exif.writeUInt32LE(1, 14);
      exif.writeUInt16LE(1, 18);
      await writeFile(
        source,
        Buffer.concat([png.subarray(0, 33), pngChunk('eXIf', exif), png.subarray(33)])
      );
      const events: ConversionEvent[] = [];
      const batch = new BatchService(
        (event) => events.push(event),
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
        join(bin, 'imagemagick/magick.exe')
      );
      batch.configureOriginals({
        journalDirectory: join(dir, 'journal'),
        quiesceSource: async () => () => {}
      });
      await batch.run(await new FileCatalog().add([source]), {
        ...defaultSettings(join(bin, 'cjxl.exe')),
        originalAction: 'keep',
        protectOriginals: false,
        outputMode: 'subfolder',
        subfolder: 'out'
      });
      const result = events.find((event) => event.type === 'file' && event.status === 'success');
      if (!result || result.type !== 'file' || !result.outputPath)
        throw new Error(JSON.stringify(events));
      const info = await runTool(join(bin, 'jxlinfo.exe'), ['-v', result.outputPath], signal);
      expect(info.stdout + info.stderr).toMatch(/(?:type:\s*"Exif"|compressed Exif metadata)/i);
    } finally {
      await rm(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    }
  },
  60000
);
it.skipIf(!available).each([
  [true, true],
  [true, false],
  [false, true],
  [false, false]
] as const)(
  'copies requested JXL creation=%s and modification=%s dates',
  async (creation, modified) => {
    const dir = await mkdtemp(join(tmpdir(), 'jxl-output-dates-'));
    try {
      const source = join(dir, 'input.png');
      await runTool(
        join(bin, 'imagemagick/magick.exe'),
        ['-size', '8x8', 'xc:red', `PNG24:${source}`],
        AbortSignal.timeout(30000)
      );
      execFileSync(
        'powershell.exe',
        [
          '-NoProfile',
          '-NonInteractive',
          '-Command',
          '(Get-Item -LiteralPath $env:JXL_TEST_SOURCE).CreationTimeUtc = [datetime]::Parse("2012-04-05T06:07:08Z").ToUniversalTime()'
        ],
        { env: { ...process.env, JXL_TEST_SOURCE: source }, windowsHide: true }
      );
      const date = new Date('2016-07-08T09:10:11Z');
      await utimes(source, date, date);
      const before = await stat(source, { bigint: true }),
        bytes = await readFile(source);
      const events: ConversionEvent[] = [];
      const batch = new BatchService(
        (event) => events.push(event),
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
        join(bin, 'imagemagick/magick.exe')
      );
      batch.configureOriginals({
        journalDirectory: join(dir, 'journal'),
        quiesceSource: async () => () => {}
      });
      await batch.run(await new FileCatalog().add([source]), {
        ...defaultSettings(join(bin, 'cjxl.exe')),
        copyOutputCreationTime: creation,
        copyOutputModifiedTime: modified,
        originalAction: 'keep',
        protectOriginals: false,
        assumeUntaggedSrgb: false,
        keepOriginalIfNotSmaller: false,
        outputMode: 'subfolder',
        subfolder: 'out'
      });
      const result = events.find((event) => event.type === 'file' && event.status === 'success');
      if (!result || result.type !== 'file' || !result.outputPath)
        throw new Error(JSON.stringify(events));
      const out = await stat(result.outputPath, { bigint: true });
      if (creation) expect(out.birthtimeNs).toBe(before.birthtimeNs);
      else expect(out.birthtimeNs).not.toBe(before.birthtimeNs);
      if (modified) expect(out.mtimeNs).toBe(before.mtimeNs);
      else expect(out.mtimeNs).not.toBe(before.mtimeNs);
      expect(await readFile(source)).toEqual(bytes);
    } finally {
      await rm(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    }
  },
  60000
);

it.skipIf(!available)(
  'keeps the original and reports a warning if copying dates fails',
  async () => {
    const dir = await mkdtemp(join(tmpdir(), 'jxl-output-date-failure-'));
    const spy = vi
      .spyOn(outputTimes, 'copyOutputTimes')
      .mockRejectedValue(new Error('timestamp unavailable'));
    try {
      const source = join(dir, 'input.png');
      await runTool(
        join(bin, 'imagemagick/magick.exe'),
        ['-size', '8x8', 'xc:red', `PNG24:${source}`],
        AbortSignal.timeout(30000)
      );
      const events: ConversionEvent[] = [];
      const batch = new BatchService(
        (event) => events.push(event),
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
        join(bin, 'imagemagick/magick.exe')
      );
      batch.configureOriginals({
        journalDirectory: join(dir, 'journal'),
        quiesceSource: async () => () => {}
      });
      await batch.run(await new FileCatalog().add([source]), {
        ...defaultSettings(join(bin, 'cjxl.exe')),
        originalAction: 'delete',
        protectOriginals: false,
        keepOriginalIfNotSmaller: false,
        outputMode: 'subfolder',
        subfolder: 'out'
      });
      expect(events).toContainEqual(
        expect.objectContaining({
          type: 'warning',
          message: expect.stringContaining('timestamp unavailable')
        })
      );
      expect(events).toContainEqual(
        expect.objectContaining({
          type: 'file',
          status: 'success',
          original: expect.objectContaining({ status: 'kept' })
        })
      );
      expect((await stat(source)).size).toBeGreaterThan(0);
    } finally {
      spy.mockRestore();
      await rm(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    }
  },
  60000
);
