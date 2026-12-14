import { describe, expect, it } from 'vitest';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { runTool } from '../src/main/conversion/encoder';
import {
  inspectIff,
  prepareIff,
  verifyIffColor,
  verifyIffLossless
} from '../src/main/conversion/iff';
import { FileCatalog } from '../src/main/files/catalog';
import { renderThumbnail } from '../src/main/previews/render-thumbnail';
import { removeTestDirectory } from './helpers/temp';
import { BatchService } from '../src/main/conversion/batch';
import { defaultSettings, applyPreset } from '../src/shared/settings';
import type { ConversionEvent } from '../src/shared/types';
import { iffColorEncoding } from '../src/main/conversion/iff-color';
import { isSourceFullyOpaque } from '../src/main/conversion/source-opacity';
import { inspectSourceContent } from '../src/main/conversion/original-protection';
import { verifyArchivePreview } from '../src/main/conversion/original-verification';

const tool = resolve('bin/oiiotool.exe');
const magick = resolve('bin/imagemagick/magick.exe');
const signal = new AbortController().signal;
describe.skipIf(process.platform !== 'win32' || !existsSync(tool))('Maya IFF', () => {
  it.each([8, 16])(
    'checks all %s-bit IFF alpha samples before accepting omitted alpha',
    async (depth) => {
      const dir = await mkdtemp(join(tmpdir(), 'jxl-iff-opacity-'));
      try {
        for (const [alpha, expected] of [
          [1, true],
          [0.5, false]
        ] as const) {
          const path = join(dir, `${alpha}.iff`);
          await runTool(
            tool,
            [
              '--no-autopremult',
              '--create',
              '8x8',
              '4',
              `--fill:color=0.2,0.3,0.4,${alpha}`,
              '8x8+0+0',
              '-d',
              `uint${depth}`,
              '-o',
              path
            ],
            signal
          );
          const content = await inspectSourceContent(path, magick, signal);
          expect(await isSourceFullyOpaque(path, magick, content, signal)).toBe(expected);
          expect(
            await isSourceFullyOpaque(path, magick, content && { ...content, frames: 2 }, signal)
          ).toBe(false);
        }
      } finally {
        await removeTestDirectory(dir);
      }
    }
  );
  it('permits an RGB archive preview only for verified opaque IFF alpha', async () => {
    const dir = await mkdtemp(join(tmpdir(), 'jxl-iff-preview-opacity-'));
    try {
      const png = join(dir, 'rgb.png'),
        output = join(dir, 'rgb.jxl');
      await runTool(magick, ['-size', '8x8', 'xc:red', `PNG24:${png}`], signal);
      await runTool(resolve('bin/cjxl.exe'), [png, output, '--effort=1'], signal);
      const tools = { inspector: resolve('bin/jxlinfo.exe'), decoder: resolve('bin/djxl.exe') };
      for (const [alpha, expected] of [
        [1, true],
        [0.5, false]
      ] as const) {
        const path = join(dir, `${alpha}.iff`);
        await runTool(
          tool,
          [
            '--no-autopremult',
            '--create',
            '8x8',
            '4',
            `--fill:color=1,0,0,${alpha}`,
            '8x8+0+0',
            '-d',
            'uint8',
            '-o',
            path
          ],
          signal
        );
        const content = await inspectSourceContent(path, magick, signal);
        expect(
          (await verifyArchivePreview(output, content, tools, signal, path, undefined, magick))
            .verified
        ).toBe(expected);
      }
    } finally {
      await removeTestDirectory(dir);
    }
  });
  it.each([8, 16])(
    'preserves %s-bit ACEScg RGBA pixels and verifies AP1/D60 metadata',
    async (depth) => {
      const dir = await mkdtemp(join(tmpdir(), 'jxl-iff-acescg-test-'));
      let prepared: Awaited<ReturnType<typeof prepareIff>> | undefined;
      try {
        const source = join(dir, 'source.iff');
        await runTool(
          tool,
          [
            '--no-autopremult',
            '--create',
            '8x8',
            '4',
            '--fill:color=0.75,0.2,0.1,0',
            '8x8+0+0',
            '--fill:color=0.1,0.3,0.7,0.5',
            '4x4+0+0',
            '-d',
            `uint${depth}`,
            '-o',
            source
          ],
          signal
        );
        const original = await readFile(source);
        prepared = await prepareIff(source, tool, 1, signal, 'acescg');
        const output = join(dir, 'acescg.jxl');
        await runTool(
          resolve('bin/cjxl.exe'),
          [
            prepared.path,
            output,
            '--distance=0',
            '--effort=1',
            '--keep_invisible=1',
            '--num_threads=1'
          ],
          signal
        );
        await verifyIffColor(output, resolve('bin/jxlinfo.exe'), 'acescg', signal);
        await expect(
          verifyIffColor(output, resolve('bin/jxlinfo.exe'), 'linear-srgb', signal)
        ).rejects.toThrow(/color interpretation/);
        await verifyIffLossless(
          source,
          output,
          prepared.directory,
          tool,
          resolve('bin/djxl.exe'),
          signal
        );
        const display = join(dir, 'display.png');
        await runTool(
          resolve('bin/djxl.exe'),
          [
            output,
            display,
            '--display_nits=203',
            '--color_space=RGB_D65_SRG_Rel_SRG',
            '--bits_per_sample=8',
            '--num_threads=1'
          ],
          signal
        );
        expect((await readFile(display)).length).toBeGreaterThan(33);
        expect(await readFile(source)).toEqual(original);
        expect(iffColorEncoding('acescg')).toContain('0.32168;0.33767');
      } finally {
        await prepared?.cleanup();
        await removeTestDirectory(dir);
      }
    },
    30000
  );
  it.each([8, 16])(
    'preserves %s-bit RGB samples in lossless conversion',
    async (depth) => {
      const dir = await mkdtemp(join(tmpdir(), 'jxl-iff-test-'));
      let prepared: Awaited<ReturnType<typeof prepareIff>> | undefined;
      try {
        const source = join(dir, 'source.iff');
        await runTool(
          tool,
          [
            '--create',
            '32x16',
            '3',
            '--fill:color=0.25,0.5,0.75',
            '32x16+0+0',
            '-d',
            `uint${depth}`,
            '-o',
            source
          ],
          signal
        );
        expect((await inspectIff(source, tool, signal)).depth).toBe(depth);
        prepared = await prepareIff(source, tool, 1, signal, depth === 8 ? 'srgb' : 'linear-srgb');
        const output = join(dir, 'image.jxl');
        await runTool(
          resolve('bin/cjxl.exe'),
          [
            prepared.path,
            output,
            '--distance=0',
            '--effort=1',
            '-x',
            `color_space=${depth === 8 ? 'RGB_D65_SRG_Rel_SRG' : 'RGB_D65_SRG_Rel_Lin'}`
          ],
          signal
        );
        const info = await runTool(resolve('bin/jxlinfo.exe'), ['-v', output], signal);
        expect(info.stdout + info.stderr).toMatch(
          depth === 8 ? /Transfer function:\s*sRGB/i : /Transfer function:\s*Linear/i
        );
        await verifyIffColor(
          output,
          resolve('bin/jxlinfo.exe'),
          depth === 8 ? 'srgb' : 'linear-srgb',
          signal
        );
        await verifyIffLossless(
          source,
          output,
          prepared.directory,
          tool,
          resolve('bin/djxl.exe'),
          signal
        );
        const [file] = await new FileCatalog().add([source]);
        expect((await renderThumbnail(file, magick, signal)).width).toBeLessThanOrEqual(192);
      } finally {
        await prepared?.cleanup();
        await removeTestDirectory(dir);
      }
    },
    30000
  );
  it('retains RGB beneath transparent pixels', async () => {
    const dir = await mkdtemp(join(tmpdir(), 'jxl-iff-test-'));
    let prepared: Awaited<ReturnType<typeof prepareIff>> | undefined;
    try {
      const source = join(dir, 'alpha.iff');
      await runTool(
        tool,
        [
          '--create',
          '4x4',
          '4',
          '--fill:color=0.75,0.2,0.1,0',
          '4x4+0+0',
          '-d',
          'uint8',
          '-o',
          source
        ],
        signal
      );
      prepared = await prepareIff(source, tool, 1, signal);
      const output = join(dir, 'output.jxl');
      await runTool(
        resolve('bin/cjxl.exe'),
        [prepared.path, output, '--distance=0', '--effort=1', '--keep_invisible=1'],
        signal
      );
      await verifyIffLossless(
        source,
        output,
        prepared.directory,
        tool,
        resolve('bin/djxl.exe'),
        signal
      );
    } finally {
      await prepared?.cleanup();
      await removeTestDirectory(dir);
    }
  }, 30000);
  it('rejects an IFF with a Z channel instead of dropping it', async () => {
    const dir = await mkdtemp(join(tmpdir(), 'jxl-iff-test-'));
    try {
      const source = join(dir, 'depth.iff');
      await runTool(
        tool,
        ['--create', '4x4', '5', '--chnames', 'R,G,B,A,Z', '-d', 'uint8', '-o', source],
        signal
      );
      await expect(prepareIff(source, tool, 1, signal)).rejects.toThrow(/extra channels/);
    } finally {
      await removeTestDirectory(dir);
    }
  });
  it.each(['linear-srgb', 'acescg'] as const)(
    'requires a color choice and keeps the %s original through batch conversion',
    async (color) => {
      const dir = await mkdtemp(join(tmpdir(), 'jxl-iff-test-'));
      try {
        const source = join(dir, 'batch.iff');
        await runTool(tool, ['--create', '8x8', '3', '-d', 'uint8', '-o', source], signal);
        const original = await readFile(source);
        const files = await new FileCatalog().add([source]);
        const tools = {
          decoder: resolve('bin/avifdec.exe'),
          inspector: resolve('bin/jxlinfo.exe')
        };
        const events: ConversionEvent[] = [];
        const batch = new BatchService((event) => events.push(event), undefined, tools, magick);
        const settings = {
          ...applyPreset(defaultSettings(resolve('bin/cjxl.exe')), 'lossless'),
          effort: 1,
          appendNames: false,
          outputMode: 'original' as const,
          originalAction: 'delete' as const,
          protectOriginals: false
        };
        await batch.run(files, settings);
        expect(
          events.some(
            (event) =>
              event.type === 'file' &&
              event.status === 'needs-review' &&
              event.message.includes('Choose the IFF source color')
          )
        ).toBe(true);
        events.length = 0;
        await batch.run(files, { ...settings, iffColor: color });
        expect(events.at(-1), JSON.stringify(events)).toMatchObject({
          type: 'finished',
          summary: { succeeded: 1, failed: 0 }
        });
        expect(
          events.some(
            (event) =>
              event.type === 'file' &&
              event.status === 'success' &&
              event.outputPath?.endsWith(`batch [${color === 'acescg' ? 'ACEScg' : 'LsRGB'}].jxl`)
          )
        ).toBe(true);
        expect(await readFile(source)).toEqual(original);
      } finally {
        await removeTestDirectory(dir);
      }
    },
    30000
  );
});

it.skipIf(!process.env.IFF_TEST_SAMPLE || !existsSync(tool))(
  'renders and losslessly verifies a supplied IFF sample',
  async () => {
    const path = process.env.IFF_TEST_SAMPLE!;
    const [file] = await new FileCatalog().add([path]);
    const preview = await renderThumbnail(file, magick, AbortSignal.timeout(12000));
    expect(preview.width).toBeGreaterThan(0);
    const prepared = await prepareIff(path, tool, 2, signal);
    try {
      const output = join(prepared.directory, 'sample.jxl');
      await runTool(
        resolve('bin/cjxl.exe'),
        [
          prepared.path,
          output,
          '--distance=0',
          '--effort=1',
          '--keep_invisible=1',
          '--num_threads=2'
        ],
        signal
      );
      await verifyIffLossless(
        path,
        output,
        prepared.directory,
        tool,
        resolve('bin/djxl.exe'),
        signal
      );
    } finally {
      await prepared.cleanup();
    }
  },
  120000
);
