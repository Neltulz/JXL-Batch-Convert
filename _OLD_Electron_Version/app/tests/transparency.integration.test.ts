import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { deflateSync } from 'node:zlib';
import { BatchService } from '../src/main/conversion/batch';
import { runTool } from '../src/main/conversion/encoder';
import { FileCatalog } from '../src/main/files/catalog';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { pngSamples } from './helpers/png';
import { pngChunk } from './helpers/png-color';
import { removeTestDirectory } from './helpers/temp';

const bin = resolve('bin');
const cjxl = join(bin, 'cjxl.exe');
const djxl = join(bin, 'djxl.exe');
const inspector = join(bin, 'jxlinfo.exe');
const magick = join(bin, 'imagemagick/magick.exe');

function transparencyFixture(): Buffer {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(32);
  header.writeUInt32BE(32, 4);
  header[8] = 16;
  header[9] = 6;
  const rows = Buffer.alloc(32 * (1 + 32 * 8));
  for (let y = 0; y < 32; y++)
    for (let x = 0; x < 32; x++) {
      const at = y * (1 + 32 * 8) + 1 + x * 8;
      // The fully transparent column deliberately contains distinct nonzero RGB.
      rows.writeUInt16BE(1234 + x * 1000, at);
      rows.writeUInt16BE(4321 + y * 1000, at + 2);
      rows.writeUInt16BE(9876 + (x + y) * 500, at + 4);
      rows.writeUInt16BE(x * 2114, at + 6);
    }
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    pngChunk('IHDR', header),
    pngChunk('sRGB', Buffer.from([0])),
    pngChunk('IDAT', deflateSync(rows)),
    pngChunk('IEND', Buffer.alloc(0))
  ]);
}

describe.skipIf(process.platform !== 'win32' || ![cjxl, djxl, inspector, magick].every(existsSync))(
  'decoded transparency preservation',
  () => {
    it.each([0, 1])('preserves exact alpha at RGB distance %s', async (distance) => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-transparency-test-'));
      try {
        const source = join(directory, 'source.png');
        const original = transparencyFixture();
        await writeFile(source, original);
        const files = await new FileCatalog().add([source]);
        const events: ConversionEvent[] = [];
        const batch = new BatchService(
          (event) => events.push(event),
          undefined,
          { decoder: join(bin, 'avifdec.exe'), inspector },
          magick
        );
        await batch.run(files, {
          ...defaultSettings(cjxl),
          distance,
          effort: 1,
          alphaDistance: 0,
          keepInvisible: true
        });
        const success = events.find((event) => event.type === 'file' && event.status === 'success');
        if (!success || success.type !== 'file' || !success.outputPath)
          throw new Error(JSON.stringify(events));
        const decoded = join(directory, 'decoded.png');
        await runTool(
          djxl,
          [success.outputPath, decoded, '--bits_per_sample=16'],
          new AbortController().signal
        );
        const expected = pngSamples(original);
        const actual = pngSamples(await readFile(decoded));
        expect(actual.length).toBe(expected.length);
        for (let at = 6; at < expected.length; at += 8)
          expect(actual.readUInt16BE(at), `alpha sample ${at / 8}`).toBe(expected.readUInt16BE(at));
        if (distance === 0) {
          // This comparison includes all hidden RGB values beneath alpha=0.
          expect(actual).toEqual(expected);
        }
      } finally {
        await removeTestDirectory(directory);
      }
    });

    it('protects a source when hidden RGB is deliberately discarded in a lossless workflow', async () => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-transparency-protection-'));
      try {
        const source = join(directory, 'source.png');
        const original = transparencyFixture();
        await writeFile(source, original);
        const files = await new FileCatalog().add([source]);
        const events: ConversionEvent[] = [];
        const batch = new BatchService(
          (event) => events.push(event),
          undefined,
          { decoder: join(bin, 'avifdec.exe'), inspector },
          magick
        );
        batch.configureOriginals({
          journalDirectory: join(directory, 'journal'),
          quiesceSource: async () => () => {}
        });
        await batch.run(files, {
          ...defaultSettings(cjxl),
          distance: 0,
          effort: 1,
          keepInvisible: false,
          originalAction: 'delete',
          protectedOriginalAction: 'keep',
          keepOriginalIfNotSmaller: false
        });
        const success = events.find((event) => event.type === 'file' && event.status === 'success');
        expect(success, JSON.stringify(events)).toMatchObject({ original: { status: 'kept' } });
        if (!success || success.type !== 'file') throw new Error(JSON.stringify(events));
        expect(success.original?.reasons.join(' ')).toMatch(/RGB.*transparent pixels/);
        expect(await readFile(source)).toEqual(original);
      } finally {
        await removeTestDirectory(directory);
      }
    });
  }
);
