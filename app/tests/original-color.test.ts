import { expect, it, vi } from 'vitest';
import { verifyOriginalEligibility } from '../src/main/conversion/original-verification';
import { runTool } from '../src/main/conversion/encoder';
import { defaultSettings } from '../src/shared/settings';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
vi.mock('../src/main/conversion/encoder', () => ({ runTool: vi.fn() }));

it('requires complete matching sRGB color information before original actions', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'jxl-color-test-'));
  try {
    const path = join(dir, 'output.jxl');
    await writeFile(path, 'output');
    const source = {
      width: 1,
      height: 1,
      depth: 8,
      frames: 1,
      alpha: false,
      orientation: 1,
      colorspace: 'sRGB',
      profiles: [],
      ancillaryMetadata: 'none' as const,
      sourceSrgb: true
    };
    const tools = { decoder: 'decoder', inspector: 'inspector' };
    const signal = new AbortController().signal;
    const base =
      'JPEG XL image, 1x1, 8-bit RGB\nHave animation: 0\nColor space: RGB\nWhite point: D65\nPrimaries: sRGB\nTransfer function: sRGB\n';
    for (const [text, valid] of [
      [base, true],
      [base.replace('Primaries: sRGB', 'Primaries: Rec.2100'), false],
      [base.replace('White point: D65', ''), false],
      [base.replace('Transfer function: sRGB', 'Transfer function: Linear'), false]
    ] as const) {
      vi.mocked(runTool).mockResolvedValue({ stdout: text, stderr: '' } as Awaited<
        ReturnType<typeof runTool>
      >);
      const result = await verifyOriginalEligibility(
        path,
        source,
        defaultSettings(),
        tools,
        signal
      );
      expect(result.verified).toBe(valid);
    }
    vi.mocked(runTool).mockResolvedValue({ stdout: base, stderr: '' } as Awaited<
      ReturnType<typeof runTool>
    >);
    expect(
      (
        await verifyOriginalEligibility(
          path,
          { ...source, profiles: ['exif'] },
          defaultSettings(),
          tools,
          signal
        )
      ).verified
    ).toBe(true);
    expect(
      (
        await verifyOriginalEligibility(
          path,
          { ...source, profiles: ['icc'] },
          defaultSettings(),
          tools,
          signal
        )
      ).verified
    ).toBe(false);
    expect(
      (
        await verifyOriginalEligibility(
          path,
          { ...source, colorspace: 'RGB' },
          defaultSettings(),
          tools,
          signal
        )
      ).verified
    ).toBe(false);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
