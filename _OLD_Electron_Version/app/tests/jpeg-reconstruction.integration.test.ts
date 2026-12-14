import { expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { runTool } from '../src/main/conversion/encoder';
import { identifyFile } from '../src/main/conversion/source-identity';
import { verifyJpegReconstruction } from '../src/main/conversion/jpeg-reconstruction';
import { removeTestDirectory } from './helpers/temp';

const magick = resolve('bin/imagemagick/magick.exe');
const cjxl = resolve('bin/cjxl.exe');
const djxl = resolve('bin/djxl.exe');
it.skipIf(process.platform !== 'win32' || ![magick, cjxl, djxl].every(existsSync))('verifies byte-identical original JPEG reconstruction', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'jxl-jpeg-test-'));
  const signal = new AbortController().signal;
  try {
    const jpeg = join(dir, 'source.jpg');
    const jxl = join(dir, 'converted.jxl');
    await runTool(magick, ['-size', '16x16', 'gradient:', jpeg], signal);
    await runTool(cjxl, [jpeg, jxl, '--lossless_jpeg=1'], signal);
    const hash = (await identifyFile(jpeg, signal)).sha256;
    expect(await verifyJpegReconstruction(jxl, djxl, hash, signal)).toBe(true);
    expect(await verifyJpegReconstruction(jxl, djxl, 'incorrect', signal)).toBe(false);
  } finally { await removeTestDirectory(dir); }
});
