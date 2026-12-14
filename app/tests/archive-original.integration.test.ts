import { expect, it } from 'vitest';
import {
  access,
  mkdir,
  mkdtemp,
  readFile,
  readdir,
  stat,
  utimes,
  writeFile
} from 'node:fs/promises';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { BatchService } from '../src/main/conversion/batch';
import { runTool } from '../src/main/conversion/encoder';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { removeTestDirectory } from './helpers/temp';
import { FileCatalog } from '../src/main/files/catalog';
import { createOriginalArchive } from '../src/main/conversion/archive-original';
import { identifyFile, SourceSnapshot } from '../src/main/conversion/source-identity';

const bin = resolve('bin');
const required = ['7za.exe', 'remove-original.exe', 'cjxl.exe', 'djxl.exe', 'jxlinfo.exe'];
let installed = process.platform === 'win32';
for (const file of required)
  try {
    await access(join(bin, file));
  } catch {
    installed = false;
  }
const exec = promisify(execFile);

it.skipIf(!installed)(
  'archives a protected original losslessly without overwriting an existing archive',
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-archive-integration-'));
    try {
      const source = join(directory, 'source [example].psd');
      const signal = new AbortController().signal;
      const magick = join(bin, 'imagemagick/magick.exe');
      await runTool(magick, ['-size', '12x8', 'xc:tomato', source], signal);
      const bytes = await readFile(source);
      const accessTime = new Date('2020-02-03T04:05:06.000Z');
      const modifiedTime = new Date('2021-03-04T05:06:07.000Z');
      await utimes(source, accessTime, modifiedTime);
      const archiveDir = join(directory, 'custom-originals');
      await mkdir(archiveDir);
      const existing = join(archiveDir, 'source [example].psd [7z LZMA2 ultra t2].7z');
      await writeFile(existing, 'do not overwrite');
      const [file] = await new FileCatalog().add([source]);
      // Preview reads may change last-access time before conversion begins.
      await utimes(source, new Date('2025-01-01T00:00:00.000Z'), modifiedTime);
      const events: ConversionEvent[] = [];
      const batch = new BatchService(
        (event) => events.push(event),
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
        magick
      );
      batch.configureOriginals({
        journalDirectory: join(directory, 'journal'),
        quiesceSource: async () => () => {}
      });
      await batch.run([file], {
        ...defaultSettings(join(bin, 'cjxl.exe')),
        effort: 1,
        originalAction: 'keep',
        protectOriginals: true,
        protectedOriginalAction: 'archive',
        originalSubfolder: 'shared-elsewhere',
        protectedOriginalDestination: 'custom',
        protectedCustomSubfolder: 'custom-originals',
        keepOriginalIfNotSmaller: false,
        outputMode: 'original',
        appendNames: false
      });
      const success = events.find((event) => event.type === 'file' && event.status === 'success');
      expect(success, JSON.stringify(events)).toMatchObject({ original: { status: 'archived' } });
      const archive = join(archiveDir, 'source [example].psd [7z LZMA2 ultra t2] (1).7z');
      expect((await readdir(archiveDir)).sort()).toEqual(
        [
          'source [example].psd [7z LZMA2 ultra t2] (1).7z',
          'source [example].psd [7z LZMA2 ultra t2].7z'
        ].sort()
      );
      const info = await stat(archive);
      expect(Math.abs(info.mtimeMs - modifiedTime.getTime())).toBeLessThan(2);
      expect(Math.abs(info.atimeMs - accessTime.getTime())).toBeLessThan(2);
      expect(await readFile(existing, 'utf8')).toBe('do not overwrite');
      await expect(stat(source)).rejects.toMatchObject({ code: 'ENOENT' });
      const extracted = await exec(
        join(bin, '7za.exe'),
        ['e', '-so', '-bd', '-y', '-spd', '--', archive, file.name],
        { encoding: 'buffer', windowsHide: true }
      );
      expect(extracted.stdout).toEqual(bytes);
      const preview = await exec(
        join(bin, '7za.exe'),
        ['e', '-so', '-bd', '-y', '-spd', '--', archive, 'preview.jxl'],
        { encoding: 'buffer', windowsHide: true }
      );
      expect(preview.stdout.length).toBeGreaterThan(12);
      const previewFile = join(directory, 'extracted-thumbnail.jxl');
      await writeFile(previewFile, preview.stdout);
      const previewInfo = await runTool(join(bin, 'jxlinfo.exe'), ['-v', previewFile], signal);
      expect(previewInfo.stdout + previewInfo.stderr).toMatch(/12x8/);
      expect(await batch.recovery()).toMatchObject([{ status: 'archived' }]);
    } finally {
      await removeTestDirectory(directory);
    }
  },
  60000
);

it.skipIf(!installed)(
  'retains the source if a 7z member does not match the original',
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-archive-mismatch-'));
    try {
      const { mkdir } = await import('node:fs/promises');
      const other = join(directory, 'other');
      await mkdir(other);
      const source = join(directory, 'source.bin');
      const wrong = join(other, 'source.bin');
      const output = join(directory, 'verified.jxl');
      await writeFile(source, 'the actual original');
      await writeFile(wrong, 'different archived bytes');
      await writeFile(output, 'verified preview');
      const signal = new AbortController().signal;
      const snapshot = await SourceSnapshot.capture(source, signal);
      const identity = snapshot.identity;
      const times = snapshot.times;
      await snapshot.close();
      const outputIdentity = await identifyFile(output, signal);
      const archive = join(directory, 'archive.7z');
      const archiveIdentity = await createOriginalArchive(
        wrong,
        archive,
        join(bin, '7za.exe'),
        times,
        signal,
        { ...defaultSettings(), archiveThumbnail: false }
      );
      const parts = (id: typeof identity) => [id.device, id.inode, String(id.size), id.sha256];
      await expect(
        runTool(
          join(bin, 'remove-original.exe'),
          [
            source,
            ...parts(identity),
            output,
            ...parts(outputIdentity),
            archive,
            ...parts(archiveIdentity),
            '--verified-archive',
            join(bin, '7za.exe'),
            times.accessNs,
            times.modifiedNs
          ],
          signal
        )
      ).rejects.toThrow(/Archive entry did not match/);
      expect(await readFile(source, 'utf8')).toBe('the actual original');
    } finally {
      await removeTestDirectory(directory);
    }
  },
  30000
);

it.skipIf(!installed)(
  'retains an original with an alternate data stream',
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-archive-stream-'));
    try {
      const source = join(directory, 'source.bin');
      const output = join(directory, 'verified.jxl');
      await writeFile(source, 'original');
      await writeFile(`${source}:extra`, 'important stream');
      await writeFile(output, 'verified preview');
      const signal = new AbortController().signal;
      const snapshot = await SourceSnapshot.capture(source, signal);
      const identity = snapshot.identity;
      const times = snapshot.times;
      await snapshot.close();
      const outputIdentity = await identifyFile(output, signal);
      const archive = join(directory, 'archive.7z');
      const archiveIdentity = await createOriginalArchive(
        source,
        archive,
        join(bin, '7za.exe'),
        times,
        signal,
        { ...defaultSettings(), archiveThumbnail: false }
      );
      const parts = (id: typeof identity) => [id.device, id.inode, String(id.size), id.sha256];
      await expect(
        runTool(
          join(bin, 'remove-original.exe'),
          [
            source,
            ...parts(identity),
            output,
            ...parts(outputIdentity),
            archive,
            ...parts(archiveIdentity),
            '--verified-archive',
            join(bin, '7za.exe'),
            times.accessNs,
            times.modifiedNs
          ],
          signal
        )
      ).rejects.toThrow(/additional file streams/);
      expect(await readFile(source, 'utf8')).toBe('original');
      expect(await readFile(`${source}:extra`, 'utf8')).toBe('important stream');
    } finally {
      await removeTestDirectory(directory);
    }
  },
  30000
);

it.skipIf(!installed)(
  'uses the selected Store preset and omits an explicitly disabled thumbnail',
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-archive-store-'));
    try {
      const source = join(directory, 'original.bin');
      const archive = join(directory, 'archive.7z');
      await writeFile(source, 'content to keep');
      const signal = new AbortController().signal;
      const snapshot = await SourceSnapshot.capture(source, signal);
      const times = snapshot.times;
      await snapshot.close();
      await createOriginalArchive(source, archive, join(bin, '7za.exe'), times, signal, {
        ...defaultSettings(),
        archivePreset: 'store',
        archiveThreads: 1,
        archiveThumbnail: false
      });
      const listing = await runTool(
        join(bin, '7za.exe'),
        ['l', '-slt', '-ba', '--', archive],
        signal
      );
      expect(listing.stdout).toMatch(/Method = Copy/);
      expect(listing.stdout).not.toContain('preview.jxl');
      expect(await readFile(source, 'utf8')).toBe('content to keep');
    } finally {
      await removeTestDirectory(directory);
    }
  },
  30000
);

it.skipIf(!installed)(
  'keeps the original when the requested thumbnail cannot be generated',
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-archive-preview-failure-'));
    try {
      const source = join(directory, 'original.bin');
      await writeFile(source, 'original');
      const signal = new AbortController().signal;
      const snapshot = await SourceSnapshot.capture(source, signal);
      const times = snapshot.times;
      await snapshot.close();
      await expect(
        createOriginalArchive(
          source,
          join(directory, 'archive.7z'),
          join(bin, '7za.exe'),
          times,
          signal,
          defaultSettings()
        )
      ).rejects.toThrow(/preview/);
      expect(await readFile(source, 'utf8')).toBe('original');
      await expect(stat(join(directory, 'archive.7z'))).rejects.toMatchObject({ code: 'ENOENT' });
      expect((await readdir(directory)).some((name) => name.startsWith('.jxl-archive-'))).toBe(
        false
      );
    } finally {
      await removeTestDirectory(directory);
    }
  },
  30000
);

it.skipIf(!installed)(
  'stores a medium preview at 1600 pixels without changing the original',
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-archive-medium-'));
    try {
      const signal = AbortSignal.timeout(60000);
      const source = join(directory, 'original.bin');
      const image = join(directory, 'image.png');
      const output = join(directory, 'converted.jxl');
      const archive = join(directory, 'archive.7z');
      await writeFile(source, 'original content');
      await runTool(
        join(bin, 'imagemagick/magick.exe'),
        ['-size', '2400x1200', 'gradient:red-blue', image],
        signal
      );
      await runTool(join(bin, 'cjxl.exe'), [image, output, '--distance=1', '--effort=1'], signal);
      const snapshot = await SourceSnapshot.capture(source, signal);
      const times = snapshot.times;
      await snapshot.close();
      await createOriginalArchive(
        source,
        archive,
        join(bin, '7za.exe'),
        times,
        signal,
        defaultSettings(),
        {
          outputPath: output,
          decoder: join(bin, 'imagemagick/magick.exe')
        }
      );
      const member = await exec(
        join(bin, '7za.exe'),
        ['e', '-so', '-bd', '-y', '-spd', '--', archive, 'preview.jxl'],
        { encoding: 'buffer', windowsHide: true }
      );
      const extracted = join(directory, 'preview.jxl');
      await writeFile(extracted, member.stdout);
      const info = await runTool(join(bin, 'jxlinfo.exe'), ['-v', extracted], signal);
      expect(info.stdout + info.stderr).toMatch(/1600x800/);
      expect(await readFile(source, 'utf8')).toBe('original content');
      expect((await readdir(directory)).some((name) => name.startsWith('.jxl-archive-'))).toBe(
        false
      );
    } finally {
      await removeTestDirectory(directory);
    }
  },
  90000
);

it.skipIf(!installed)(
  'stores a verified protected archive beside the source when the normal action is recycle',
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-archive-recycle-'));
    try {
      const source = join(directory, 'source.psd');
      const signal = AbortSignal.timeout(60000);
      const magick = join(bin, 'imagemagick/magick.exe');
      await runTool(magick, ['-size', '12x8', 'xc:tomato', source], signal);
      const before = await readFile(source);
      const [file] = await new FileCatalog().add([source]);
      const events: ConversionEvent[] = [];
      const batch = new BatchService(
        (event) => events.push(event),
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
        magick
      );
      batch.configureOriginals({
        journalDirectory: join(directory, 'journal'),
        quiesceSource: async () => () => {}
      });
      await batch.run([file], {
        ...defaultSettings(join(bin, 'cjxl.exe')),
        effort: 1,
        originalAction: 'recycle',
        protectedOriginalDestination: 'input',
        protectOriginals: true,
        protectedOriginalAction: 'archive',
        originalSubfolder: 'custom-originals',
        keepOriginalIfNotSmaller: false,
        outputMode: 'original',
        appendNames: false
      });
      const success = events.find((event) => event.type === 'file' && event.status === 'success');
      expect(success, JSON.stringify(events)).toMatchObject({ original: { status: 'archived' } });
      const archive = join(directory, 'source.psd [7z LZMA2 ultra t2].7z');
      const extracted = await exec(
        join(bin, '7za.exe'),
        ['e', '-so', '-bd', '-y', '-spd', '--', archive, file.name],
        { encoding: 'buffer', windowsHide: true }
      );
      expect(extracted.stdout).toEqual(before);
      await expect(stat(join(directory, 'custom-originals'))).rejects.toMatchObject({
        code: 'ENOENT'
      });
    } finally {
      await removeTestDirectory(directory);
    }
  },
  90000
);

it.skipIf(!installed)(
  'keeps the recycle archive location when IFF safety rules override the normal action',
  async () => {
    const directory = await mkdtemp(join(tmpdir(), 'jxl-archive-iff-recycle-'));
    try {
      const source = join(directory, 'source.iff');
      const signal = AbortSignal.timeout(60000);
      const magick = join(bin, 'imagemagick/magick.exe');
      await runTool(
        join(bin, 'oiiotool.exe'),
        ['--create', '12x8', '3', '-d', 'uint8', '-o', source],
        signal
      );
      const before = await readFile(source);
      const [file] = await new FileCatalog().add([source]);
      const events: ConversionEvent[] = [];
      const batch = new BatchService(
        (event) => events.push(event),
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
        magick
      );
      batch.configureOriginals({
        journalDirectory: join(directory, 'journal'),
        quiesceSource: async () => () => {}
      });
      await batch.run([file], {
        ...defaultSettings(join(bin, 'cjxl.exe')),
        effort: 1,
        iffColor: 'srgb',
        originalAction: 'recycle',
        protectedOriginalDestination: 'input',
        protectOriginals: true,
        protectedOriginalAction: 'archive',
        originalSubfolder: 'custom-originals',
        keepOriginalIfNotSmaller: false,
        outputMode: 'original',
        appendNames: false
      });
      const success = events.find((event) => event.type === 'file' && event.status === 'success');
      expect(success, JSON.stringify(events)).toMatchObject({ original: { status: 'archived' } });
      const archive = join(directory, 'source.iff [7z LZMA2 ultra t2].7z');
      const extracted = await exec(
        join(bin, '7za.exe'),
        ['e', '-so', '-bd', '-y', '-spd', '--', archive, file.name],
        { encoding: 'buffer', windowsHide: true }
      );
      expect(extracted.stdout).toEqual(before);
      await expect(stat(join(directory, 'custom-originals'))).rejects.toMatchObject({
        code: 'ENOENT'
      });
    } finally {
      await removeTestDirectory(directory);
    }
  },
  90000
);
