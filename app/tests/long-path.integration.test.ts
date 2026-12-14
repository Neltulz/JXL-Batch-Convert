import { expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve, toNamespacedPath } from 'node:path';
import { FileCatalog } from '../src/main/files/catalog';
import { BatchService } from '../src/main/conversion/batch';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { longPathToolArgument, runTool } from '../src/main/conversion/encoder';
import { prepareRaster } from '../src/main/conversion/raster';
import { prepareExr } from '../src/main/conversion/exr';
import { removeTestDirectory } from './helpers/temp';
import { withSrgbChunk } from './helpers/png-color';

const bin = resolve('bin');
const cjxl = join(bin, 'cjxl.exe');
const decoder = join(bin, 'djxl.exe');
const inspector = join(bin, 'jxlinfo.exe');
const magick = join(bin, 'imagemagick/magick.exe');

it.skipIf(process.platform !== 'win32')('extends only recognized path-bearing arguments', () => {
  const path = join('C:\\', 'a'.repeat(200), 'b'.repeat(80), 'image.tif');
  const extended = toNamespacedPath(path);
  expect(longPathToolArgument(`TIFF:${path}[0]`)).toBe(`TIFF:${extended}[0]`);
  expect(longPathToolArgument(`EXR:${path}`)).toBe(`EXR:${extended}`);
  for (const coder of ['PPM', 'PNM', 'PAM', 'PGX'])
    expect(longPathToolArgument(`${coder}:${path}[0]`)).toBe(`${coder}:${extended}[0]`);
  expect(longPathToolArgument(`icc_pathname=${path}`)).toBe(`icc_pathname=${extended}`);
  expect(longPathToolArgument(`unrelated=${path}`)).toBe(`unrelated=${path}`);
  expect(longPathToolArgument(`UNKNOWN:${path}`)).toBe(`UNKNOWN:${path}`);
  expect(longPathToolArgument('TIFF:relative.tif[0]')).toBe('TIFF:relative.tif[0]');
});

it.skipIf(process.platform !== 'win32' || !existsSync(magick))(
  'decodes TIFF and EXR inputs in long directories through their coder prefixes',
  async () => {
    const root = await mkdtemp(join(tmpdir(), 'jxl-long-coders-'));
    const signal = new AbortController().signal;
    try {
      let dir = root;
      while (dir.length < 290) dir = join(dir, 'long-directory-name-1234567890');
      await mkdir(dir, { recursive: true });
      for (const extension of ['tiff', 'exr']) {
        const fixture = join(root, `fixture.${extension}`);
        await runTool(magick, ['-size', '4x3', 'xc:red', fixture], signal);
        const source = join(dir, `source.${extension}`);
        await writeFile(source, await readFile(fixture));
        const prepared =
          extension === 'tiff'
            ? await prepareRaster(source, magick, 1, signal)
            : await prepareExr(source, magick, 1, signal, true);
        try {
          expect((await readFile(prepared.path)).length).toBeGreaterThan(0);
        } finally {
          await prepared.cleanup();
        }
      }
    } finally {
      await removeTestDirectory(root);
    }
  },
  30000
);

it.skipIf(process.platform !== 'win32' || ![cjxl, decoder, inspector, magick].every(existsSync))(
  'catalogs, converts, verifies and moves an original in a path longer than MAX_PATH',
  async () => {
    const root = await mkdtemp(join(tmpdir(), 'jxl-long-path-'));
    try {
      let dir = root;
      while (dir.length < 290) dir = join(dir, 'long-directory-name-1234567890');
      await mkdir(dir, { recursive: true });
      const source = join(dir, 'source.png');
      const fixture = join(root, 'fixture.png');
      await runTool(
        magick,
        ['-size', '4x3', 'xc:red', '-strip', `PNG24:${fixture}`],
        new AbortController().signal
      );
      const original = withSrgbChunk(await readFile(fixture));
      await writeFile(source, original);
      const files = await new FileCatalog().add([source]);
      expect(files).toHaveLength(1);
      const events: ConversionEvent[] = [];
      const batch = new BatchService(
        (event) => events.push(event),
        undefined,
        { decoder: join(bin, 'avifdec.exe'), inspector },
        magick
      );
      batch.configureOriginals({
        journalDirectory: join(root, 'journal'),
        quiesceSource: async () => () => {}
      });
      await batch.run(files, {
        ...defaultSettings(cjxl),
        effort: 1,
        appendNames: false,
        originalAction: 'move',
        protectOriginals: false,
        keepOriginalIfNotSmaller: false
      });
      expect(events.at(-1), JSON.stringify(events)).toMatchObject({
        type: 'finished',
        summary: { succeeded: 1, failed: 0 }
      });
      expect(
        events.find((event) => event.type === 'file' && event.status === 'success'),
        JSON.stringify(events)
      ).toMatchObject({ original: { status: 'moved' } });
      expect(await readFile(join(dir, '_JXLBC_Originals', 'source [original].png'))).toEqual(original);
    } finally {
      await removeTestDirectory(root);
    }
  },
  30000
);
