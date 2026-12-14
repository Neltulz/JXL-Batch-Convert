import { extname } from 'node:path';
import { runTool } from './encoder';
import { readPngMetadata } from './png-metadata';
import { inspectJxr, jxrDecoder } from './jxr';
import { rasterCoders } from '../../shared/formats';
import { iffTool, inspectIff } from './iff';

/** Detected source properties, not the precision of a decoded intermediate. */
export interface ImageProperties {
  bitDepth?: number;
  hdr?: 'PQ' | 'HLG' | 'scRGB';
}
export interface ImageInspectionTools {
  avifDecoder?: string;
  jxlInspector?: string;
  imageDecoder?: string;
}
function properties(depth: number, transfer?: number): ImageProperties {
  return {
    bitDepth: Number.isInteger(depth) && depth > 0 && depth <= 64 ? depth : undefined,
    hdr: transfer === 16 ? 'PQ' : transfer === 18 ? 'HLG' : undefined
  };
}
export function parseAvifProperties(info: string): ImageProperties {
  return properties(
    Number(info.match(/Bit Depth\s*:\s*(\d+)/i)?.[1]),
    Number(info.match(/Transfer Char\.\s*:\s*(\d+)/i)?.[1])
  );
}
export function parseJxlProperties(info: string): ImageProperties {
  const transfer = info.match(/Transfer function:\s*(PQ|HLG)\b/i)?.[1]?.toUpperCase();
  return properties(
    Number(info.match(/\b(\d+)-bit\b/i)?.[1]),
    transfer === 'PQ' ? 16 : transfer === 'HLG' ? 18 : undefined
  );
}
export function imagePropertyTag(info: ImageProperties = {}): string {
  const tags = [
    info.hdr ? `HDR-${info.hdr}` : '',
    Number.isInteger(info.bitDepth) && info.bitDepth! >= 10 && info.bitDepth! <= 64
      ? `src-${info.bitDepth}bit`
      : ''
  ].filter(Boolean);
  return tags.length ? ` [${tags.join(' ')}]` : '';
}
export async function inspectImageProperties(
  file: string,
  tools: ImageInspectionTools,
  signal: AbortSignal
): Promise<ImageProperties> {
  const extension = extname(file).toLowerCase();
  if (extension === '.iff' && tools.imageDecoder)
    return { bitDepth: (await inspectIff(file, iffTool(tools.imageDecoder), signal)).depth };
  // ImageMagick reports its working depth for EXR, not the source channel type.
  if (extension === '.exr') return {};
  if (['.jxr', '.wdp', '.hdp'].includes(extension) && tools.imageDecoder) {
    const info = await inspectJxr(file, jxrDecoder(tools.imageDecoder), signal);
    return { bitDepth: info.bitDepth, hdr: info.linear && !info.hasIcc ? 'scRGB' : undefined };
  }
  if (extension === '.png' || extension === '.apng') {
    const metadata = await readPngMetadata(file);
    return properties(metadata.depth, metadata.transfer);
  }
  if (extension === '.avif' && tools.avifDecoder) {
    const info = await runTool(tools.avifDecoder, ['--info', '--jobs', '1', '--', file], signal);
    return parseAvifProperties(info.stdout + info.stderr);
  }
  if (extension === '.jxl' && tools.jxlInspector) {
    const info = await runTool(tools.jxlInspector, ['-v', file], signal);
    return parseJxlProperties(info.stdout + info.stderr);
  }
  if (tools.imageDecoder) {
    // -ping asks for source metadata; do not infer source precision from the
    // converter's deliberately 16-bit intermediate. Use frame zero here; the
    // normal conversion path still validates multi-page/animated input.
    const info = await runTool(
      tools.imageDecoder,
      [
        'identify',
        '-quiet',
        '-limit',
        'thread',
        '1',
        '-limit',
        'memory',
        '512MiB',
        '-limit',
        'map',
        '1GiB',
        '-ping',
        '-format',
        extension === '.heic' || extension === '.heif' ? '%z|%[heic:cicp]' : '%z',
        `${rasterCoders[extension.slice(1)] ? `${rasterCoders[extension.slice(1)]}:` : ''}${file}[0]`
      ],
      signal
    );
    const [depth, cicp] = info.stdout.trim().split('|');
    const transfer = Number(cicp?.split('/')[1]);
    // ImageMagick's SUN coder reports its Q16 working precision even for
    // 24-bit RGB rasters (8 bits/channel). Do not label that as 16-bit source.
    const sourceDepth = ['.ras', '.sun'].includes(extension)
      ? Math.min(Number(depth), 8)
      : Number(depth);
    return properties(sourceDepth, transfer);
  }
  throw new Error('No metadata inspector is available for this input format.');
}
