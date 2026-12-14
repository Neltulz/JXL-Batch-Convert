import { describe, it, expect } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, stat } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { prepareJxr } from '../src/main/conversion/jxr';
import { runTool } from '../src/main/conversion/encoder';
import { FileCatalog } from '../src/main/files/catalog';
import { renderThumbnail } from '../src/main/previews/render-thumbnail';
import { removeTestDirectory } from './helpers/temp';

const bin = resolve('bin');
const decoder = join(bin, 'jxr-decode.exe');
const magick = join(bin, 'imagemagick/magick.exe');
const signal = new AbortController().signal;
describe.skipIf(process.platform !== 'win32' || !existsSync(decoder))(
  'reduced-resolution JXR thumbnails',
  () => {
    it('bounds float intermediates before tone mapping and retains highlights and negative values', async () => {
      const path = resolve('tests/fixtures/jxr/preview-hdr32.jxr');
      const before = await readFile(path);
      const preview = await prepareJxr(path, decoder, signal, true);
      try {
        const pfm = await readFile(preview.path);
        const header = pfm.toString('ascii', 0, 100).match(/^PF\n(\d+) (\d+)\n-1.0\n/)!;
        expect(header).not.toBeNull();
        expect([Number(header[1]), Number(header[2])]).toEqual([192, 80]);
        expect(pfm.length).toBeLessThanOrEqual(192 * 192 * 12 + 100);
        let minimum = Infinity,
          maximum = -Infinity;
        for (let i = header[0].length; i < pfm.length; i += 4) {
          minimum = Math.min(minimum, pfm.readFloatLE(i));
          maximum = Math.max(maximum, pfm.readFloatLE(i));
        }
        expect(minimum).toBeLessThan(0);
        expect(maximum).toBeGreaterThan(1);
        const [file] = await new FileCatalog().add([path]);
        expect(await renderThumbnail(file, magick, signal)).toMatchObject({
          width: 192,
          height: 80
        });
        expect(await readFile(path)).toEqual(before);
      } finally {
        await preview.cleanup();
      }
    });
    it.skipIf(!process.env.JXR_THUMBNAIL_BENCHMARK)(
      'measures the original full-size route against the reduced route',
      async () => {
        const source = process.env.JXR_THUMBNAIL_BENCHMARK!;
        const directory = await mkdtemp(join(tmpdir(), 'jxl-thumbnail-benchmark-'));
        let full: Awaited<ReturnType<typeof prepareJxr>> | undefined;
        try {
          const start = performance.now();
          full = await prepareJxr(source, decoder, signal);
          const encoded = join(directory, 'full.jxl'),
            sdr = join(directory, 'full.png');
          await runTool(
            join(bin, 'cjxl.exe'),
            [full.path, encoded, '--distance=0.01', '--effort=1', '--num_threads=1', ...full.args],
            signal
          );
          await runTool(
            join(bin, 'djxl.exe'),
            [
              encoded,
              sdr,
              '--display_nits=203',
              '--color_space=RGB_D65_SRG_Rel_SRG',
              '--bits_per_sample=16',
              '--num_threads=1'
            ],
            signal
          );
          await runTool(
            magick,
            [
              '-limit',
              'thread',
              '1',
              sdr,
              '-resize',
              '192x192>',
              '-depth',
              '8',
              `PNG32:${join(directory, 'baseline.png')}`
            ],
            signal
          );
          const baselineMs = performance.now() - start;
          const [file] = await new FileCatalog().add([source]);
          const reducedStart = performance.now();
          const preview = await renderThumbnail(file, magick, signal);
          const reducedMs = performance.now() - reducedStart;
          expect(preview.width).toBeLessThanOrEqual(192);
          console.log(
            JSON.stringify({
              baselineMs: Math.round(baselineMs),
              reducedMs: Math.round(reducedMs),
              speedup: Number((baselineMs / reducedMs).toFixed(2)),
              fullPfmBytes: (await stat(full.path)).size
            })
          );
        } finally {
          await full?.cleanup();
          await removeTestDirectory(directory);
        }
      },
      60000
    );
  }
);
