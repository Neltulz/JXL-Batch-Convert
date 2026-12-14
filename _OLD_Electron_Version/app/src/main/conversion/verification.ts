import { runTool } from './encoder';
import type { PngMetadata } from './png-metadata';

export async function verifyHighDepthOutput(
  file: string,
  metadata: PngMetadata,
  tools: { inspector: string },
  signal: AbortSignal,
  expectedDepth = 16
): Promise<void> {
  const inspected = await runTool(tools.inspector, ['-v', file], signal);
  const info = inspected.stdout + inspected.stderr;
  assertBitDepth(info, expectedDepth);
  if (metadata.transfer === 16 && !/Transfer function:\s*PQ\b/i.test(info))
    throw new Error('JXL verification failed: PQ transfer function was lost.');
  if (metadata.transfer === 18 && !/Transfer function:\s*HLG\b/i.test(info))
    throw new Error('JXL verification failed: HLG transfer function was lost.');
  if ([16, 18].includes(metadata.transfer ?? 0)) {
    if (!/Primaries:\s*Rec\.2100/i.test(info))
      throw new Error('JXL verification failed: BT.2020 primaries were lost.');
    if (!/White point:\s*D65\b/i.test(info))
      throw new Error('JXL verification failed: D65 white point was lost.');
  }
}

function assertBitDepth(info: string, expected: number): void {
  if (Number(info.match(/\b(\d+)-bit\b/)?.[1]) !== expected)
    throw new Error(`JXL verification failed: expected ${expected}-bit output.`);
}

export async function verifyOutputBitDepth(
  file: string,
  expected: number,
  tools: { inspector: string },
  signal: AbortSignal
): Promise<void> {
  const inspected = await runTool(tools.inspector, ['-v', file], signal);
  assertBitDepth(inspected.stdout + inspected.stderr, expected);
}
