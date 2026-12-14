import { rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { runTool } from './encoder';
import { readPngMetadata, type PngMetadata } from './png-metadata';
import { createTemporaryDirectory } from './temporary-directory';

export interface AvifTools {
  decoder: string;
  inspector: string;
}
export interface PreparedAvif {
  path: string;
  metadata: PngMetadata;
  description: string;
  cleanup(): Promise<void>;
}
export async function prepareAvif(
  input: string,
  tools: AvifTools,
  threads: number,
  signal: AbortSignal
): Promise<PreparedAvif> {
  const directory = await createTemporaryDirectory('avif');
  const cleanup = async (): Promise<void> => {
    if (dirname(resolve(directory)) !== resolve(tmpdir()))
      throw new Error('Invalid AVIF temporary directory.');
    await rm(directory, { recursive: true, force: true });
  };
  try {
    const output = join(directory, 'decoded.png');
    const decoded = await runTool(
      tools.decoder,
      ['--depth', '16', '--jobs', String(threads), '--png-compress', '0', '--', input, output],
      signal
    );
    const information = decoded.stdout + decoded.stderr;
    const frames = information.match(/(\d+) frames?\b/i);
    if (!frames || Number(frames[1]) !== 1)
      throw new Error(
        'Only still-image AVIF input is supported; animated AVIF is not converted to a single frame.'
      );
    const gainMap = information.match(/Gain map\s*:\s*(\S+)/i)?.[1];
    if (!gainMap || gainMap.toLowerCase() !== 'absent')
      throw new Error(
        'AVIF gain maps are not supported. Use an AVIF with directly encoded PQ or HLG HDR pixels.'
      );
    const sourceDepth = Number(information.match(/Bit Depth\s*:\s*(\d+)/i)?.[1]);
    if (![8, 10, 12, 16].includes(sourceDepth))
      throw new Error('Could not determine AVIF bit depth.');
    const sourceTransfer = Number(information.match(/Transfer Char\.\s*:\s*(\d+)/i)?.[1]);
    const sourcePrimaries = Number(information.match(/Color Primaries\s*:\s*(\d+)/i)?.[1]);
    const metadata = await readPngMetadata(output);
    if (metadata.depth !== 16)
      throw new Error('Refusing AVIF conversion: the intermediate was reduced below 16 bits.');
    if (!metadata.hasIcc) {
      if (
        !metadata.primaries ||
        metadata.primaries === 2 ||
        !metadata.transfer ||
        metadata.transfer === 2
      )
        throw new Error('AVIF color metadata is unspecified. Refusing to guess SDR or HDR.');
      if (metadata.transfer !== sourceTransfer || metadata.primaries !== sourcePrimaries)
        throw new Error('AVIF color metadata changed during decoding.');
      if ([16, 18].includes(metadata.transfer) && metadata.primaries !== 9)
        throw new Error('HDR AVIF currently requires BT.2020 primaries (PQ or HLG).');
    }
    const hdr =
      metadata.transfer === 16
        ? 'PQ HDR'
        : metadata.transfer === 18
          ? 'HLG HDR'
          : metadata.hasIcc
            ? 'embedded ICC profile'
            : 'SDR';
    return {
      path: output,
      metadata,
      description: `${sourceDepth}-bit AVIF → 16-bit RGB; ${hdr}. No tone mapping.`,
      cleanup
    };
  } catch (error) {
    await cleanup();
    throw error;
  }
}
