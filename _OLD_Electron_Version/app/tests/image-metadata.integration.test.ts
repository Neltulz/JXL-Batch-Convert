import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, stat } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { inspectImageMetadata } from '../src/main/previews/image-metadata';
import { runTool } from '../src/main/conversion/encoder';
import { FileCatalog } from '../src/main/files/catalog';
import { removeTestDirectory } from './helpers/temp';

const decoder = resolve('bin/imagemagick/magick.exe');
describe.skipIf(process.platform !== 'win32' || !existsSync(decoder))(
  'source hover metadata',
  () => {
    it.each(['jpg', 'tiff', 'exr', 'avif', 'jxl'])(
      'inspects %s with bounded metadata-only tools',
      async (extension) => {
        const directory = await mkdtemp(join(tmpdir(), 'jxl-hover-metadata-'));
        try {
          const path = join(directory, `image.${extension}`);
          const signal = AbortSignal.timeout(5000);
          await runTool(decoder, ['-size', '320x160', 'xc:tomato', path], signal);
          const before = await readFile(path);
          const [file] = await new FileCatalog().add([path]);
          const metadata = await inspectImageMetadata(file, decoder, signal);
          expect(metadata).toMatchObject({ width: 320, height: 160 });
          if (extension === 'exr' && existsSync(resolve('bin/oiiotool.exe'))) {
            expect([16, 32]).toContain(metadata.bitDepth);
            expect(metadata.sampleType).toBe('floating-point');
          } else if (extension === 'exr') expect(metadata.bitDepth).toBeUndefined();
          else expect(metadata.bitDepth).toBeGreaterThanOrEqual(8);
          expect(await readFile(path)).toEqual(before);
        } finally {
          await removeTestDirectory(directory);
        }
      },
      10000
    );
  }
);

it.skipIf(!process.env.IFF_TEST_SAMPLE || !existsSync(decoder))(
  'reports metadata for a supplied Maya IFF without modifying it',
  async () => {
    const path = process.env.IFF_TEST_SAMPLE!;
    const before = await stat(path);
    const [file] = await new FileCatalog().add([path]);
    const metadata = await inspectImageMetadata(file, decoder, AbortSignal.timeout(5000));
    expect(metadata.width).toBeGreaterThan(0);
    expect(metadata.height).toBeGreaterThan(0);
    expect([8, 16]).toContain(metadata.bitDepth);
    expect([3, 4]).toContain(metadata.channels);
    if (process.env.IFF_TEST_EXPECTED_WIDTH)
      expect(metadata.width).toBe(Number(process.env.IFF_TEST_EXPECTED_WIDTH));
    if (process.env.IFF_TEST_EXPECTED_HEIGHT)
      expect(metadata.height).toBe(Number(process.env.IFF_TEST_EXPECTED_HEIGHT));
    const after = await stat(path);
    expect({ size: after.size, mtimeMs: after.mtimeMs }).toEqual({
      size: before.size,
      mtimeMs: before.mtimeMs
    });
  },
  10000
);

it.skipIf(!process.env.EXR_TEST_SAMPLE || !existsSync(resolve('bin/oiiotool.exe')))(
  'reports the native sample precision for a supplied EXR',
  async () => {
    const [file] = await new FileCatalog().add([process.env.EXR_TEST_SAMPLE!]);
    const metadata = await inspectImageMetadata(file, decoder, AbortSignal.timeout(5000));
    expect(metadata.width).toBeGreaterThan(0);
    expect(metadata.height).toBeGreaterThan(0);
    expect([16, 32]).toContain(metadata.bitDepth);
    if (process.env.EXR_TEST_EXPECTED_DEPTH)
      expect(metadata.bitDepth).toBe(Number(process.env.EXR_TEST_EXPECTED_DEPTH));
  },
  10000
);
