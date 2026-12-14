import { rm } from 'node:fs/promises';
import { dirname, join } from 'node:path';
import { runTool } from './encoder';
import { createTemporaryDirectory } from './temporary-directory';
import { readPngMetadata } from './png-metadata';
import { acescgChromaticities, tagIffPng, type IffColor } from './iff-color';

export function iffTool(imageDecoder: string): string {
  return join(dirname(dirname(imageDecoder)), 'oiiotool.exe');
}

export async function inspectIff(path: string, tool: string, signal: AbortSignal) {
  const result = await runTool(tool, ['--info', '-v', '-a', path], signal);
  const match = result.stdout.match(/:\s*(\d+)\s*x\s*(\d+),\s*(\d+) channel,\s*([\w/]+)\s+iff\b/i);
  if (!match) throw new Error('Unsupported or unrecognized Maya IFF image.');
  const width = Number(match[1]);
  const height = Number(match[2]);
  const channels = Number(match[3]);
  if (
    !width ||
    !height ||
    ![3, 4].includes(channels) ||
    !['uint8', 'uint16'].includes(match[4].toLowerCase())
  )
    throw new Error('IFF depth or extra channels are not supported; original retained.');
  return { width, height, channels, depth: match[4].toLowerCase() === 'uint8' ? 8 : 16 };
}

export async function prepareIff(
  path: string,
  tool: string,
  threads: number,
  signal: AbortSignal,
  color: IffColor = 'srgb'
) {
  const info = await inspectIff(path, tool, signal);
  const directory = await createTemporaryDirectory('iff');
  const cleanup = () => rm(directory, { recursive: true, force: true });
  try {
    const output = join(directory, 'decoded.png');
    await runTool(
      tool,
      [
        '--threads',
        String(Math.max(1, threads)),
        '--noautocc',
        '--no-autopremult',
        path,
        '--attrib',
        'oiio:ColorSpace',
        color === 'srgb' ? 'sRGB' : 'Linear',
        '--attrib:type=int',
        'oiio:UnassociatedAlpha',
        '1',
        '-d',
        `uint${info.depth}`,
        '-o',
        output
      ],
      signal
    );
    await tagIffPng(output, color, signal);
    const metadata = await readPngMetadata(output);
    if (metadata.depth !== info.depth)
      throw new Error('IFF decoder did not retain source precision.');
    await compareIff(path, output, tool, signal);
    return { path: output, metadata, info, directory, cleanup };
  } catch (error) {
    await cleanup();
    throw error;
  }
}

async function compareIff(source: string, decoded: string, tool: string, signal: AbortSignal) {
  await runTool(
    tool,
    [
      '--threads',
      '1',
      '--noautocc',
      '--no-autopremult',
      source,
      decoded,
      '--fail',
      '0',
      '--failpercent',
      '0',
      '--diff'
    ],
    signal
  );
}

export async function verifyIffLossless(
  source: string,
  output: string,
  directory: string,
  tool: string,
  decoder: string,
  signal: AbortSignal
): Promise<void> {
  const decoded = join(directory, 'verified.png');
  await runTool(decoder, [output, decoded, '--num_threads=1'], signal);
  await compareIff(source, decoded, tool, signal);
}

export async function verifyIffColor(
  output: string,
  inspector: string,
  color: IffColor,
  signal: AbortSignal
): Promise<void> {
  const result = await runTool(inspector, ['-v', output], signal);
  const text = result.stdout + result.stderr;
  const transfer =
    color === 'srgb' ? /Transfer function:\s*sRGB\b/i : /Transfer function:\s*Linear\b/i;
  const custom = color === 'acescg';
  const white = text.match(/White point:\s*Custom\s*\(x=([-\d.]+),y=([-\d.]+)\)/i);
  const primaries = text.match(
    /Primaries:\s*Custom\s*-\s*red\(x=([-\d.]+),y=([-\d.]+)\),\s*green\(x=([-\d.]+),y=([-\d.]+)\),\s*blue\(x=([-\d.]+),y=([-\d.]+)\)/i
  );
  const coordinates =
    primaries && white ? [...primaries.slice(1), ...white.slice(1)].map(Number) : [];
  const matchingAces =
    coordinates.length === 8 &&
    coordinates.every(
      (value, i) => Number.isFinite(value) && Math.abs(value - acescgChromaticities[i]) <= 0.000011
    );
  if (
    !/Color space:\s*RGB\b/i.test(text) ||
    (custom
      ? !matchingAces
      : !/White point:\s*D65\b/i.test(text) || !/Primaries:\s*sRGB\b/i.test(text)) ||
    !transfer.test(text)
  )
    throw new Error('IFF output color interpretation could not be verified.');
}
