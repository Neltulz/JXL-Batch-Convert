import { dirname, join } from 'node:path';
import type { InputFile } from '../../shared/types';
import { runTool } from '../conversion/encoder';
import { readPngMetadata } from '../conversion/png-metadata';
import { parseAvifProperties, parseJxlProperties } from '../conversion/image-properties';
import { rasterCoders, imageExtensions } from '../../shared/formats';

export interface PreviewColor {
  depth: number;
  transfer?: number;
  primaries?: number;
  hasIcc: boolean;
}
export function previewTools(decoder: string) {
  const bin = dirname(dirname(decoder));
  return {
    avif: join(bin, 'avifdec.exe'),
    inspector: join(bin, 'jxlinfo.exe'),
    encoder: join(bin, 'cjxl.exe'),
    decoder: join(bin, 'djxl.exe'),
    srgb: join(dirname(decoder), 'sRGB.icc')
  };
}
export async function inspectPreviewColor(
  file: InputFile,
  decoder: string,
  signal: AbortSignal
): Promise<PreviewColor> {
  const extension = file.extension.toLowerCase();
  if (['.png', '.apng'].includes(extension)) return readPngMetadata(file.path);
  const tools = previewTools(decoder);
  if (extension === '.avif') {
    const result = await runTool(tools.avif, ['--info', '--jobs', '1', '--', file.path], signal);
    const info = result.stdout + result.stderr;
    if (!/Gain map\s*:\s*absent/i.test(info)) throw new Error('Gain-map preview is not supported.');
    const parsed = parseAvifProperties(info);
    if (!parsed.bitDepth) throw new Error('Unknown AVIF precision.');
    return {
      depth: parsed.bitDepth,
      transfer: Number(info.match(/Transfer Char\.\s*:\s*(\d+)/i)?.[1]),
      primaries: Number(info.match(/Color Primaries\s*:\s*(\d+)/i)?.[1]),
      hasIcc: /ICC Profile\s*:\s*(?!absent|0 bytes)\S+/i.test(info)
    };
  }
  if (extension === '.jxl') {
    const result = await runTool(tools.inspector, ['-v', file.path], signal);
    const info = result.stdout + result.stderr;
    const parsed = parseJxlProperties(info);
    if (!parsed.bitDepth) throw new Error('Unknown JXL precision.');
    return {
      depth: parsed.bitDepth,
      transfer: parsed.hdr === 'PQ' ? 16 : parsed.hdr === 'HLG' ? 18 : undefined,
      primaries: /Primaries:\s*Rec\.2100/i.test(info)
        ? 9
        : /Primaries:.*P3/i.test(info)
          ? 12
          : /Primaries:\s*sRGB/i.test(info)
            ? 1
            : undefined,
      hasIcc: /ICC profile/i.test(info)
    };
  }
  const suffix = extension.slice(1);
  if (!imageExtensions.includes(suffix)) throw new Error('Unsupported preview format.');
  const coder =
    rasterCoders[suffix] ??
    (['jpg', 'jpeg', 'jpe', 'jfif'].includes(suffix) ? 'JPEG' : suffix.toUpperCase());
  const result = await runTool(
    decoder,
    [
      'identify',
      '-quiet',
      '-limit',
      'thread',
      '1',
      '-limit',
      'memory',
      '128MiB',
      '-limit',
      'map',
      '256MiB',
      '-ping',
      '-format',
      '%z|%[profiles]|%[heic:cicp]',
      `${coder}:${file.path}[0]`
    ],
    signal
  );
  const [depth, profiles, cicp] = result.stdout.trim().split('|');
  const [primaries, transfer] = (cicp ?? '').split('/').map(Number);
  return {
    depth: Number(depth),
    primaries,
    transfer,
    hasIcc: profiles?.toLowerCase().includes('icc') ?? false
  };
}
export function needsToneMapping(color: PreviewColor): boolean {
  // Precision alone says nothing about HDR. PQ and HLG are explicit signals.
  return color.transfer === 16 || color.transfer === 18;
}
