import { existsSync } from 'node:fs';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { expect, it } from 'vitest';
import { inspectSourceSrgb } from '../src/main/conversion/source-color';
import { isUntaggedSrgbCandidate } from '../src/main/conversion/source-untagged';
import { runTool } from '../src/main/conversion/encoder';
import { pngChunk, withSrgbChunk } from './helpers/png-color';
import { BatchService } from '../src/main/conversion/batch';
import { FileCatalog } from '../src/main/files/catalog';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';

const magick = resolve('bin/imagemagick/magick.exe');
it.skipIf(!existsSync(magick))(
  'recognizes real PNG and JFIF color while rejecting conflicting signals',
  async () => {
    const dir = await mkdtemp(join(tmpdir(), 'jxl-source-color-'));
    try {
      const png = join(dir, 'source.png'),
        jpeg = join(dir, 'source.jpg');
      const signal = new AbortController().signal;
      await runTool(magick, ['-size', '2x2', 'xc:red', `PNG24:${png}`], signal);
      await runTool(magick, ['-size', '2x2', 'xc:red', '-strip', jpeg], signal);
      const basePng = await readFile(png);
      const standardGamma = Buffer.alloc(4);
      standardGamma.writeUInt32BE(45455);
      await writeFile(
        png,
        Buffer.concat([
          basePng.subarray(0, 33),
          pngChunk('gAMA', standardGamma),
          basePng.subarray(33)
        ])
      );
      expect(await inspectSourceSrgb(png)).toBe(true);
      await writeFile(png, withSrgbChunk(basePng));
      expect(await inspectSourceSrgb(png)).toBe(true);
      expect(await isUntaggedSrgbCandidate(png)).toBe(false);
      expect(await inspectSourceSrgb(jpeg)).toBe(false); // JFIF alone is not an sRGB declaration.
      const plainJpeg = await readFile(jpeg);
      expect(await isUntaggedSrgbCandidate(jpeg)).toBe(true);
      const tiff = Buffer.alloc(44);
      tiff.write('II', 0);
      tiff.writeUInt16LE(42, 2);
      tiff.writeUInt32LE(8, 4);
      tiff.writeUInt16LE(1, 8);
      tiff.writeUInt16LE(0x8769, 10);
      tiff.writeUInt16LE(4, 12);
      tiff.writeUInt32LE(1, 14);
      tiff.writeUInt32LE(26, 18);
      tiff.writeUInt16LE(1, 26);
      tiff.writeUInt16LE(0xa001, 28);
      tiff.writeUInt16LE(3, 30);
      tiff.writeUInt32LE(1, 32);
      tiff.writeUInt16LE(1, 36);
      const exifPayload = Buffer.concat([Buffer.from('Exif\0\0'), tiff]);
      const exifHeader = Buffer.alloc(4);
      exifHeader.writeUInt16BE(0xffe1);
      exifHeader.writeUInt16BE(exifPayload.length + 2, 2);
      const jpegBytes = Buffer.concat([
        plainJpeg.subarray(0, 2),
        exifHeader,
        exifPayload,
        plainJpeg.subarray(2)
      ]);
      await writeFile(jpeg, jpegBytes);
      expect(await isUntaggedSrgbCandidate(jpeg)).toBe(false);
      expect(await inspectSourceSrgb(jpeg)).toBe(true);
      const icc = Buffer.concat([
        jpegBytes.subarray(0, 2),
        Buffer.from([0xff, 0xe2, 0x00, 0x10]),
        Buffer.from('ICC_PROFILE\0', 'ascii'),
        Buffer.from([1, 1]),
        jpegBytes.subarray(2)
      ]);
      await writeFile(jpeg, icc);
      expect(await inspectSourceSrgb(jpeg)).toBe(false);
      const pngBytes = await readFile(png);
      const incompatibleGamma = Buffer.alloc(4);
      incompatibleGamma.writeUInt32BE(100000);
      await writeFile(
        png,
        Buffer.concat([
          pngBytes.subarray(0, 33),
          pngChunk('gAMA', incompatibleGamma),
          pngBytes.subarray(33)
        ])
      );
      expect(await inspectSourceSrgb(png)).toBe(false);
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  }
);

it.skipIf(!existsSync(magick) || process.platform !== 'win32')(
  'assumes sRGB only when enabled and protects the untagged original',
  async () => {
    const dir = await mkdtemp(join(tmpdir(), 'jxl-untagged-test-'));
    const signal = new AbortController().signal;
    try {
      const source = join(dir, 'source.png');
      await runTool(magick, ['-size', '4x4', 'xc:red', '-strip', `PNG24:${source}`], signal);
      const data = await readFile(source);
      const chunks: Buffer[] = [data.subarray(0, 8)];
      for (let pos = 8; pos + 12 <= data.length;) {
        const length = data.readUInt32BE(pos),
          type = data.toString('ascii', pos + 4, pos + 8);
        if (!['sRGB', 'gAMA', 'cHRM', 'iCCP', 'cICP', 'eXIf'].includes(type))
          chunks.push(data.subarray(pos, pos + length + 12));
        pos += length + 12;
        if (type === 'IEND') break;
      }
      const original = Buffer.concat(chunks);
      await writeFile(source, original);
      expect(await isUntaggedSrgbCandidate(source)).toBe(true);
      const bin = resolve('bin');
      for (const enabled of [false, true]) {
        const events: ConversionEvent[] = [];
        const batch = new BatchService(
          (event) => events.push(event),
          undefined,
          { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') },
          magick
        );
        batch.configureOriginals({
          journalDirectory: join(dir, `journal-${enabled}`),
          quiesceSource: async () => () => {}
        });
        await batch.run(await new FileCatalog().add([source]), {
          ...defaultSettings(join(bin, 'cjxl.exe')),
          assumeUntaggedSrgb: enabled,
          outputMode: 'specific',
          outputDir: join(dir, `out-${enabled}`),
          originalAction: 'delete',
          protectOriginals: false,
          keepOriginalIfNotSmaller: false,
          effort: 4
        });
        const success = events.find((event) => event.type === 'file' && event.status === 'success');
        expect(success, JSON.stringify(events)).toMatchObject({
          original: { status: enabled ? 'kept' : 'blocked' }
        });
        expect(await readFile(source)).toEqual(original);
      }
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  },
  60000
);
