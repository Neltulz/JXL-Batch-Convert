import { expect, it, vi } from 'vitest';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { runTool } from '../src/main/conversion/encoder';
import {
  verifyPreservedOutput,
  verifyOriginalEligibility
} from '../src/main/conversion/original-verification';
import { defaultSettings } from '../src/shared/settings';
vi.mock('../src/main/conversion/encoder', () => ({ runTool: vi.fn() }));

it('validates preserved EXR output without weakening eligibility for deletion', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'jxl-preserved-check-'));
  try {
    const path = join(dir, 'output.jxl');
    await writeFile(path, 'output');
    const source = {
      width: 2,
      height: 1,
      depth: 32,
      frames: 1,
      alpha: false,
      orientation: 1,
      colorspace: 'RGB',
      profiles: []
    };
    const tools = { decoder: 'decoder', inspector: 'inspector' },
      signal = new AbortController().signal;
    const text =
      'JPEG XL image, 2x1, 32-bit float (8 exponent bits) RGB\nHave animation: 0\nWhite point: D65\nPrimaries: sRGB\nTransfer function: Linear\n';
    vi.mocked(runTool).mockResolvedValue({ stdout: text, stderr: '' } as Awaited<
      ReturnType<typeof runTool>
    >);
    expect(
      (await verifyPreservedOutput(path, 'image.exr', source, defaultSettings(), tools, signal))
        .verified
    ).toBe(true);
    expect(
      (await verifyOriginalEligibility(path, source, defaultSettings(), tools, signal)).verified
    ).toBe(false);
    for (const invalid of [
      text.replace('2x1', '3x1'),
      text.replace('32-bit float (8 exponent bits)', '16-bit'),
      text.replace('Transfer function: Linear', 'Transfer function: sRGB')
    ]) {
      vi.mocked(runTool).mockResolvedValue({ stdout: invalid, stderr: '' } as Awaited<
        ReturnType<typeof runTool>
      >);
      expect(
        (await verifyPreservedOutput(path, 'image.exr', source, defaultSettings(), tools, signal))
          .verified
      ).toBe(false);
    }
    expect(
      (
        await verifyPreservedOutput(
          path,
          'image.exr',
          source,
          defaultSettings(),
          { inspector: 'inspector' },
          signal
        )
      ).verified
    ).toBe(false);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

it('requires composite alpha, selected precision, and recognized color for raster preserved moves', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'jxl-preserved-raster-'));
  try {
    const path = join(dir, 'output.jxl');
    await writeFile(path, 'output');
    const source = {
      width: 2,
      height: 1,
      depth: 8,
      frames: 1,
      alpha: true,
      orientation: 1,
      colorspace: 'sRGB',
      profiles: []
    };
    const tools = { decoder: 'decoder', inspector: 'inspector' },
      signal = new AbortController().signal;
    const text =
      'JPEG XL image, 2x1, 16-bit RGBA\nHave animation: 0\nColor space: RGB\nWhite point: D65\nPrimaries: sRGB\nTransfer function: sRGB\n';
    for (const format of ['image.psd', 'image.tiff']) {
      vi.mocked(runTool).mockResolvedValue({ stdout: text, stderr: '' } as Awaited<
        ReturnType<typeof runTool>
      >);
      expect(
        (await verifyPreservedOutput(path, format, source, defaultSettings(), tools, signal))
          .verified
      ).toBe(true);
      for (const invalid of [
        text.replace('RGBA', 'RGB'),
        text.replace('16-bit', '8-bit'),
        text.replace('White point: D65', 'White point: unknown')
      ]) {
        vi.mocked(runTool).mockResolvedValue({ stdout: invalid, stderr: '' } as Awaited<
          ReturnType<typeof runTool>
        >);
        expect(
          (await verifyPreservedOutput(path, format, source, defaultSettings(), tools, signal))
            .verified
        ).toBe(false);
      }
      vi.mocked(runTool).mockResolvedValue({
        stdout: text.replace('16-bit', '8-bit'),
        stderr: ''
      } as Awaited<ReturnType<typeof runTool>>);
      expect(
        (
          await verifyPreservedOutput(
            path,
            format,
            source,
            { ...defaultSettings(), outputBitDepth: 8 },
            tools,
            signal
          )
        ).verified
      ).toBe(true);
    }
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
