import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { BatchService } from '../src/main/conversion/batch';
import { runTool } from '../src/main/conversion/encoder';
import { FileCatalog } from '../src/main/files/catalog';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { hdrPng, pngSamples } from './helpers/png';
import { removeTestDirectory } from './helpers/temp';

const bin = resolve('bin');
const cjxl = join(bin, 'cjxl.exe');
const djxl = join(bin, 'djxl.exe');
const avifenc = join(bin, 'avifenc.exe');
const tools = { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') };
const signal = new AbortController().signal;

describe.skipIf(
  process.platform !== 'win32' ||
    ![cjxl, djxl, avifenc, tools.decoder, tools.inspector].every(existsSync)
)('explicit output bit depth', () => {
  it.each([16, 18])(
    'keeps HDR transfer %s while changing color precision',
    async (transfer) => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-depth-test-'));
      try {
        const png = join(directory, 'source.png');
        const avif = join(directory, 'source.avif');
        const baseline = join(directory, 'baseline.png');
        await writeFile(png, hdrPng(transfer, true));
        await runTool(
          avifenc,
          [
            '--depth',
            '10',
            '--yuv',
            '444',
            '--cicp',
            `9/${transfer}/9`,
            '--speed',
            '10',
            '--',
            png,
            avif
          ],
          signal
        );
        await runTool(tools.decoder, ['--depth', '16', '--', avif, baseline], signal);
        const original = pngSamples(await readFile(baseline));
        const files = await new FileCatalog().add([avif]);
        for (const outputBitDepth of [8, 10, 12, 16] as const) {
          for (const distance of [0, 1]) {
            const events: ConversionEvent[] = [];
            const outputDir = join(directory, `${outputBitDepth}-${distance}`);
            await new BatchService((event) => events.push(event), undefined, tools).run(files, {
              ...defaultSettings(cjxl),
              outputBitDepth,
              distance,
              effort: 1,
              appendNames: false,
              outputMode: 'specific',
              outputDir
            });
            expect(events.at(-1), JSON.stringify(events)).toMatchObject({
              type: 'finished',
              summary: { succeeded: 1, failed: 0 }
            });
            const success = events.find(
              (event) => event.type === 'file' && event.status === 'success'
            );
            if (!success || success.type !== 'file' || !success.outputPath)
              throw new Error('Missing output');
            const output = success.outputPath;
            const info = await runTool(tools.inspector, ['-v', output], signal);
            expect(info.stdout).toMatch(new RegExp(`\\b${outputBitDepth}-bit`));
            expect(info.stdout).toContain(`Transfer function: ${transfer === 16 ? 'PQ' : 'HLG'}`);
            expect(info.stdout).toContain('Primaries: Rec.2100');
            const decoded = join(directory, 'decoded.png');
            await runTool(djxl, [output, decoded, '--bits_per_sample=16'], signal);
            const samples = pngSamples(await readFile(decoded));
            expect(samples.length).toBe(original.length);
            if (distance === 0) {
              const max = 2 ** outputBitDepth - 1;
              for (let position = 0; position < samples.length; position += 2) {
                const source = original.readUInt16BE(position);
                const alpha = position % 8 === 6;
                const expected = alpha
                  ? source
                  : Math.round((Math.round((source / 65535) * max) / max) * 65535);
                expect(Math.abs(samples.readUInt16BE(position) - expected)).toBeLessThanOrEqual(1);
              }
            }
          }
        }
      } finally {
        await removeTestDirectory(directory);
      }
    },
    30000
  );
});
