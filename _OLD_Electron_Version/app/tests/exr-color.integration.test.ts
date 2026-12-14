import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import {
  exrColorEncoding,
  exrLinearColors,
  resolveExrColor,
  verifyExrColorOutput,
  type ExrLinearColor
} from '../src/main/conversion/exr-color';
import { runTool } from '../src/main/conversion/encoder';
import { removeTestDirectory } from './helpers/temp';

function chromaticities(data: Buffer): { type: string; value: Buffer } | undefined {
  let position = 8;
  const string = () => {
    const end = data.indexOf(0, position);
    const value = data.toString('ascii', position, end);
    position = end + 1;
    return value;
  };
  while (true) {
    const name = string();
    if (!name) return;
    const type = string();
    const length = data.readUInt32LE(position);
    position += 4;
    const value = data.subarray(position, position + length);
    if (name === 'chromaticities') return { type, value };
    position += length;
  }
}
function floats(data: Buffer): number[] {
  const header = /^PF\s+(\d+)\s+(\d+)\s+(-?\d+(?:\.\d+)?)\s/.exec(data.toString('latin1', 0, 100));
  if (!header) throw new Error('Invalid RGB float test intermediate.');
  return Array.from({ length: Number(header[1]) * Number(header[2]) * 3 }, (_, i) =>
    Number(header[3]) < 0
      ? data.readFloatLE(header[0].length + i * 4)
      : data.readFloatBE(header[0].length + i * 4)
  );
}

const tool = resolve('bin/oiiotool.exe');
const decoder = resolve('bin/imagemagick/magick.exe');
describe.skipIf(process.platform !== 'win32' || !existsSync(tool) || !existsSync(decoder))(
  'tagged wide-gamut RGB EXR',
  () => {
    it.each(['acescg', 'linear-rec2020', 'linear-p3'] as ExrLinearColor[])(
      'preserves tagged %s float samples through native JXL encoding and verifies its metadata',
      async (color) => {
        const directory = await mkdtemp(join(tmpdir(), 'jxl-exr-color-test-'));
        const signal = AbortSignal.timeout(30000);
        try {
          const values = Array.from({ length: 36 }, (_, i) =>
            i === 0 ? -0.25 : i === 1 ? 2 : (i + 1) / 16
          );
          const bytes = Buffer.alloc(values.length * 4);
          values.forEach((value, i) => bytes.writeFloatLE(value, i * 4));
          const raw = join(directory, 'source.pfm');
          const source = join(directory, 'source.exr');
          const prepared = join(directory, 'decoded.pfm');
          const output = join(directory, 'output.jxl');
          const decoded = join(directory, 'verified.pfm');
          await writeFile(raw, Buffer.concat([Buffer.from('PF\n4 3\n-1.0\n'), bytes]));
          await runTool(
            tool,
            [
              '--threads',
              '1',
              '--noautocc',
              raw,
              '--attrib:type=float[8]',
              'chromaticities',
              exrLinearColors[color].chromaticities.join(','),
              '-d',
              'float',
              '-o',
              source
            ],
            signal
          );
          const before = await readFile(source);
          expect(resolveExrColor(chromaticities(before))).toEqual({ colorSpace: color });
          // This is the existing no-alpha EXR decoder path; metadata assignment must not change RGB samples.
          await runTool(
            decoder,
            [
              source,
              '-define',
              'quantum:format=floating-point',
              '-depth',
              '32',
              '-type',
              'TrueColor',
              `PFM:${prepared}`
            ],
            signal
          );
          expect(floats(await readFile(prepared))).toEqual(values);
          await runTool(
            resolve('bin/cjxl.exe'),
            [
              prepared,
              output,
              '--distance=0',
              '--effort=4',
              '--modular_colorspace=0',
              '--modular_predictor=0',
              '--modular_palette_colors=0',
              '--num_threads=1',
              '-x',
              `color_space=${exrColorEncoding(color)}`,
              '--intensity_target=80'
            ],
            signal
          );
          await verifyExrColorOutput(output, color, resolve('bin/jxlinfo.exe'), signal);
          await runTool(
            resolve('bin/djxl.exe'),
            [
              output,
              decoded,
              `--color_space=${exrColorEncoding(color)}`,
              '--bits_per_sample=32',
              '--num_threads=1'
            ],
            signal
          );
          expect(floats(await readFile(decoded))).toEqual(values);
          expect(await readFile(source)).toEqual(before);
        } finally {
          await removeTestDirectory(directory);
        }
      },
      30000
    );
  }
);
