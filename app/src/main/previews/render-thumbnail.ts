import { mkdtemp, readFile, rm, stat } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import type { InputFile, ThumbnailPreview } from '../../shared/types';
import { rasterCoders } from '../../shared/formats';
import { runTool } from '../conversion/encoder';
import { inspectPreviewColor, needsToneMapping, previewTools } from './color-metadata';
import { toneMapPreview } from './tone-map';

const directCoders: Record<string, string> = {
  avif: 'AVIF',
  jxl: 'JXL',
  jpg: 'JPEG',
  jpeg: 'JPEG',
  jpe: 'JPEG',
  jfif: 'JPEG',
  png: 'PNG',
  apng: 'PNG',
  gif: 'GIF',
  ppm: 'PPM',
  pnm: 'PNM',
  pfm: 'PFM',
  pam: 'PAM',
  pgx: 'PGX'
};
/** Display-only preview; never writes to the original or conversion outputs. */
export async function renderThumbnail(
  file: InputFile,
  decoder: string,
  signal: AbortSignal
): Promise<ThumbnailPreview> {
  const extension = file.extension.slice(1).toLowerCase();
  const coder = rasterCoders[extension] ?? directCoders[extension];
  if (!coder) throw new Error('Unsupported thumbnail format.');
  const directory = await mkdtemp(join(tmpdir(), 'jxl-thumbnail-'));
  try {
    const output = join(directory, 'preview.png');
    const limits = [
      '-limit',
      'thread',
      '1',
      '-limit',
      'memory',
      '128MiB',
      '-limit',
      'map',
      '256MiB',
      '-limit',
      'disk',
      '256MiB',
      '-limit',
      'time',
      '10'
    ];
    const color = await inspectPreviewColor(file, decoder, signal);
    let input = `${coder}:${file.path}[0]`;
    const hdr = needsToneMapping(color);
    if (hdr) input = await toneMapPreview(input, color, directory, decoder, limits, signal);
    const profile =
      hdr || color.hasIcc ? ['-profile', previewTools(decoder).srgb] : ['-colorspace', 'sRGB'];
    await runTool(
      decoder,
      [
        ...limits,
        input,
        '-auto-orient',
        ...profile,
        '-resize',
        '192x192>',
        '-strip',
        '-define',
        'png:include-chunk=sRGB',
        '-depth',
        '8',
        `PNG32:${output}`
      ],
      signal
    );
    if ((await stat(output)).size > 256 * 1024) throw new Error('Thumbnail exceeds size limit.');
    const data = await readFile(output);
    if (
      data.length < 24 ||
      !data.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))
    )
      throw new Error('Invalid thumbnail image.');
    const width = data.readUInt32BE(16);
    const height = data.readUInt32BE(20);
    if (!width || !height || width > 192 || height > 192)
      throw new Error('Invalid thumbnail dimensions.');
    return { dataUrl: `data:image/png;base64,${data.toString('base64')}`, width, height };
  } finally {
    if (
      dirname(resolve(directory)) !== resolve(tmpdir()) ||
      !basename(directory).startsWith('jxl-thumbnail-')
    )
      throw new Error('Invalid thumbnail temporary directory.');
    await rm(directory, { recursive: true, force: true });
  }
}
