import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { BatchService } from '../src/main/conversion/batch';
import { FileCatalog } from '../src/main/files/catalog';
import { runTool } from '../src/main/conversion/encoder';
import { defaultSettings } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { hdrPng, pngSamples } from './helpers/png';
import { removeTestDirectory } from './helpers/temp';
import { inspectImageProperties } from '../src/main/conversion/image-properties';

const bin = resolve('bin');
const tools = { decoder: join(bin, 'avifdec.exe'), inspector: join(bin, 'jxlinfo.exe') };
const avifenc = join(bin, 'avifenc.exe');
const cjxl = join(bin, 'cjxl.exe');
const djxl = join(bin, 'djxl.exe');
const signal = new AbortController().signal;
describe.skipIf(
  process.platform !== 'win32' ||
    ![tools.decoder, tools.inspector, avifenc, cjxl, djxl].every(existsSync)
)('real HDR AVIF → JXL pipeline', () => {
  it.each([
    { transfer: 16, depth: 10, alpha: false },
    { transfer: 18, depth: 10, alpha: false },
    { transfer: 16, depth: 12, alpha: true }
  ])(
    'preserves $depth-bit transfer $transfer and alpha=$alpha through a 16-bit intermediate',
    async ({ transfer, depth, alpha }) => {
      const directory = await mkdtemp(join(tmpdir(), 'jxl-hdr-test-'));
      try {
        const source = join(directory, 'source HDR.png');
        const avif = join(directory, 'source HDR.avif');
        const baseline = join(directory, 'baseline.png');
        await writeFile(source, hdrPng(transfer, alpha));
        await runTool(
          avifenc,
          [
            '--depth',
            String(depth),
            '--yuv',
            '444',
            '--cicp',
            `9/${transfer}/9`,
            '--range',
            'limited',
            '--speed',
            '10',
            '--qcolor',
            '95',
            '--',
            source,
            avif
          ],
          signal
        );
        await runTool(tools.decoder, ['--depth', '16', '--', avif, baseline], signal);
        const files = await new FileCatalog().add([avif]);
        for (const distance of [0, 0.5, 1]) {
          const events: ConversionEvent[] = [];
          const settings = {
            ...defaultSettings(cjxl),
            distance,
            mathMode: distance === 0 ? ('modular' as const) : ('vardct' as const),
            effort: distance === 1 ? 7 : 1,
            appendNames: false,
            outputMode: 'specific' as const,
            outputDir: join(directory, `d${distance}`)
          };
          const batch = new BatchService((event) => events.push(event), undefined, tools);
          await batch.run(files, settings);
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
          const inspected = await runTool(tools.inspector, ['-v', output], signal);
          expect(inspected.stdout).toContain('16-bit');
          await expect(
            inspectImageProperties(output, { jxlInspector: tools.inspector }, signal)
          ).resolves.toEqual({ bitDepth: 16, hdr: transfer === 16 ? 'PQ' : 'HLG' });
          expect(inspected.stdout).toContain(
            `Transfer function: ${transfer === 16 ? 'PQ' : 'HLG'}`
          );
          expect(inspected.stdout).toContain('Primaries: Rec.2100');
          expect(inspected.stdout).toContain(
            alpha ? 'Number of extra channels: 1' : 'Number of extra channels: 0'
          );
          if (distance === 0) {
            const roundtrip = join(directory, 'roundtrip.png');
            await runTool(djxl, [output, roundtrip, '--bits_per_sample=16'], signal);
            expect(pngSamples(await readFile(roundtrip))).toEqual(
              pngSamples(await readFile(baseline))
            );
          }
        }
      } finally {
        await removeTestDirectory(directory);
      }
    },
    30000
  );
});
