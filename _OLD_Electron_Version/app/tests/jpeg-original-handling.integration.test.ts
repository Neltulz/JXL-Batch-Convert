import { expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import {
  copyFile,
  mkdtemp,
  readFile,
  readdir,
  rm,
  stat,
  utimes,
  writeFile
} from 'node:fs/promises';
import { execFileSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { BatchService } from '../src/main/conversion/batch';
import { runTool } from '../src/main/conversion/encoder';
import { FileCatalog } from '../src/main/files/catalog';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { identifyFile } from '../src/main/conversion/source-identity';

const bin = resolve('bin');
const available =
  process.platform === 'win32' &&
  ['cjxl.exe', 'jxlinfo.exe', 'djxl.exe', 'remove-original.exe', 'imagemagick/magick.exe'].every(
    (name) => existsSync(join(bin, name))
  );

it.skipIf(!available).each([
  [false, false],
  [true, false],
  [true, true]
] as const)(
  'uses normal move handling for JPEG re-encode=%s and assumption=%s, without a 7z archive',
  async (reencode, assumeUntaggedSrgb) => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-jpeg-handling-'));
    try {
      const source = join(directory, 'source.jpg');
      await runTool(
        join(bin, 'imagemagick/magick.exe'),
        ['-size', '100x100', 'gradient:', source],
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
      const modified = new Date('2016-07-08T09:10:11Z');
      await utimes(source, modified, modified);
      const sourceTimes = await stat(source, { bigint: true });
      const original = await readFile(source);
      const events: ConversionEvent[] = [];
      const batch = new BatchService(
        (event) => events.push(event),
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
        join(bin, 'imagemagick/magick.exe')
      );
      batch.configureOriginals({
        journalDirectory: join(directory, 'journal'),
        quiesceSource: async () => () => {}
      });
      await batch.run(await new FileCatalog().add([source]), {
        ...defaultSettings(join(bin, 'cjxl.exe')),
        assumeUntaggedSrgb,
        forceVardct: reencode,
        jpegFallback: false,
        outputMode: 'subfolder',
        subfolder: 'output',
        originalAction: 'move',
        originalSubfolder: 'originals',
        protectedOriginalDestination: 'custom',
        protectedCustomSubfolder: 'protected',
        protectedOriginalAction: 'archive',
        keepOriginalIfNotSmaller: false
      });
      const result = events.find((event) => event.type === 'file' && event.status === 'success');
      expect(result, JSON.stringify(events)).toMatchObject({ original: { status: 'moved' } });
      expect(await readFile(join(directory, 'originals', 'source [original].jpg'))).toEqual(
        original
      );
      const movedTimes = await stat(join(directory, 'originals', 'source [original].jpg'), {
        bigint: true
      });
      expect(movedTimes.birthtimeNs).toBe(sourceTimes.birthtimeNs);
      expect(movedTimes.mtimeNs).toBe(sourceTimes.mtimeNs);
      expect((await readdir(directory)).some((name) => name.endsWith('.7z'))).toBe(false);
    } finally {
      await rm(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    }
  },
  60000
);

it.skipIf(!available)(
  'refuses to remove the source when copied stream bytes differ',
  async () => {
    const dir = await mkdtemp(join(tmpdir(), 'jxl-stream-mismatch-'));
    const signal = new AbortController().signal;
    try {
      const source = join(dir, 'source.jpg'),
        copy = join(dir, 'copy.jpg'),
        output = join(dir, 'out.jxl');
      await writeFile(source, 'source');
      await writeFile(`${source}:extra`, 'original stream');
      await copyFile(source, copy);
      await writeFile(`${copy}:extra`, 'modified stream');
      await writeFile(output, 'verified output');
      const a = await identifyFile(source, signal),
        b = await identifyFile(output, signal),
        c = await identifyFile(copy, signal);
      const args = [
        source,
        a.device,
        a.inode,
        String(a.size),
        a.sha256,
        output,
        b.device,
        b.inode,
        String(b.size),
        b.sha256,
        copy,
        c.device,
        c.inode,
        String(c.size),
        c.sha256
      ];
      await expect(runTool(join(bin, 'remove-original.exe'), args, signal)).rejects.toThrow(
        /streams differ/i
      );
      expect(await readFile(source, 'utf8')).toBe('source');
      expect(await readFile(`${source}:extra`, 'utf8')).toBe('original stream');
    } finally {
      await rm(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    }
  },
  60000
);

it.skipIf(!available)(
  'moves a JPEG original only after verifying its additional file stream',
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-jpeg-stream-'));
    try {
      const source = join(directory, 'source.jpg');
      await runTool(
        join(bin, 'imagemagick/magick.exe'),
        ['-size', '20x20', 'gradient:', source],
        AbortSignal.timeout(30000)
      );
      const original = await readFile(source);
      await writeFile(`${source}:extra`, 'preserve this stream');
      const events: ConversionEvent[] = [];
      const batch = new BatchService(
        (event) => events.push(event),
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
        join(bin, 'imagemagick/magick.exe')
      );
      batch.configureOriginals({
        journalDirectory: join(directory, 'journal'),
        quiesceSource: async () => () => {}
      });
      await batch.run(await new FileCatalog().add([source]), {
        ...defaultSettings(join(bin, 'cjxl.exe')),
        assumeUntaggedSrgb: false,
        forceVardct: false,
        outputMode: 'subfolder',
        subfolder: 'output',
        originalAction: 'move',
        protectedOriginalAction: 'archive',
        keepOriginalIfNotSmaller: false
      });
      const result = events.find((event) => event.type === 'file' && event.status === 'success');
      expect(result, JSON.stringify(events)).toMatchObject({ original: { status: 'moved' } });
      if (!result || result.type !== 'file' || !result.original?.destinationPath)
        throw new Error('Missing moved path');
      expect(await readFile(result.original.destinationPath)).toEqual(original);
      expect(await readFile(`${result.original.destinationPath}:extra`, 'utf8')).toBe(
        'preserve this stream'
      );
    } finally {
      await rm(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    }
  },
  60000
);
