import { expect, it, vi } from 'vitest';
import { verifyHighDepthOutput } from '../src/main/conversion/verification';
import { runTool } from '../src/main/conversion/encoder';
vi.mock('../src/main/conversion/encoder', () => ({ runTool: vi.fn() }));
it('requires D65 as well as BT.2020 primaries and PQ transfer', async () => {
  const signal = new AbortController().signal;
  const metadata = { depth: 16, primaries: 9, transfer: 16, hasIcc: false };
  const text =
    'JPEG XL image, 16-bit RGB\nWhite point: D65\nPrimaries: Rec.2100\nTransfer function: PQ\n';
  vi.mocked(runTool).mockResolvedValue({ stdout: text, stderr: '' } as Awaited<
    ReturnType<typeof runTool>
  >);
  await expect(
    verifyHighDepthOutput('output', metadata, { inspector: 'inspector' }, signal)
  ).resolves.toBeUndefined();
  vi.mocked(runTool).mockResolvedValue({
    stdout: text.replace('White point: D65', 'White point: DCI'),
    stderr: ''
  } as Awaited<ReturnType<typeof runTool>>);
  await expect(
    verifyHighDepthOutput('output', metadata, { inspector: 'inspector' }, signal)
  ).rejects.toThrow(/D65/);
});
