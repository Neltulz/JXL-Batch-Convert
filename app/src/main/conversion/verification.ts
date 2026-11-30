import { runTool } from './encoder';
import type { PngMetadata } from './png-metadata';

export async function verifyHighDepthOutput(
  file: string,
  metadata: PngMetadata,
  tools: { inspector: string },
  signal: AbortSignal
): Promise<void> {
  const inspected = await runTool(tools.inspector, ['-v', file], signal);
  const info = inspected.stdout + inspected.stderr;
  if (!/16-bit/.test(info)) throw new Error('JXL verification failed: expected 16-bit output.');
  if (metadata.transfer === 16 && !/Transfer function:\s*PQ\b/i.test(info))
    throw new Error('JXL verification failed: PQ transfer function was lost.');
  if (metadata.transfer === 18 && !/Transfer function:\s*HLG\b/i.test(info))
    throw new Error('JXL verification failed: HLG transfer function was lost.');
  if ([16, 18].includes(metadata.transfer ?? 0) && !/Primaries:\s*Rec\.2100/i.test(info))
    throw new Error('JXL verification failed: BT.2020 primaries were lost.');
}
