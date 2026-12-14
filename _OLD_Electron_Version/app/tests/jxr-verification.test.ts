import { expect, it, vi } from 'vitest';
import { runTool } from '../src/main/conversion/encoder';
import { verifyJxrOutput } from '../src/main/conversion/jxr';
vi.mock('../src/main/conversion/encoder', () => ({ runTool: vi.fn() }));
it('requires D65 for floating-point linear sRGB output', async () => {
  const info = { width: 1, height: 1, alpha: false, bitDepth: 32, linear: true, hasIcc: false };
  const text =
    'JPEG XL image, 32-bit float (8 exponent bits) RGB\nWhite point: D65\nPrimaries: sRGB\nTransfer function: Linear';
  vi.mocked(runTool).mockResolvedValue({ stdout: text, stderr: '' } as Awaited<
    ReturnType<typeof runTool>
  >);
  await expect(
    verifyJxrOutput('output', info, 'inspector', new AbortController().signal)
  ).resolves.toBeUndefined();
  vi.mocked(runTool).mockResolvedValue({
    stdout: text.replace('White point: D65', 'White point: DCI'),
    stderr: ''
  } as Awaited<ReturnType<typeof runTool>>);
  await expect(
    verifyJxrOutput('output', info, 'inspector', new AbortController().signal)
  ).rejects.toThrow(/color encoding/);
});
