import { readFile, rm, stat } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import type { InputFile, ThumbnailPreview } from '../../shared/types';
import { rasterCoders } from '../../shared/formats';
import { runTool } from '../conversion/encoder';
import { inspectPreviewColor, needsToneMapping, previewTools } from './color-metadata';
import { toneMapPreview } from './tone-map';
import { prepareJxr, jxrDecoder } from '../conversion/jxr';
import { thumbnailThreads } from './resources';
import { createTemporaryDirectory } from '../conversion/temporary-directory';
import { iffTool, inspectIff } from '../conversion/iff';

const directCoders: Record<string, string> = {
  exr: 'EXR',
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
  signal: AbortSignal,
  options: { maxDimension?: number; maxBytes?: number; scratchDiskMiB?: number } = {}
): Promise<ThumbnailPreview> {
  const maxDimension = options.maxDimension ?? 192;
  const maxBytes = options.maxBytes ?? 256 * 1024;
  const scratchDiskMiB = options.scratchDiskMiB;
  if (
    !Number.isInteger(maxDimension) ||
    maxDimension < 1 ||
    maxDimension > 1600 ||
    !Number.isSafeInteger(maxBytes) ||
    maxBytes < 1 ||
    maxBytes > 16 * 1024 * 1024 ||
    (scratchDiskMiB !== undefined &&
      (!Number.isInteger(scratchDiskMiB) || scratchDiskMiB < 256 || scratchDiskMiB > 8192))
  )
    throw new Error('Invalid preview size.');
  const extension = file.extension.slice(1).toLowerCase();
  const isJxr = ['jxr', 'wdp', 'hdp'].includes(extension);
  const isIff = extension === 'iff';
  const coder = rasterCoders[extension] ?? directCoders[extension];
  if (!coder && !isJxr && !isIff) throw new Error('Unsupported thumbnail format.');
  const directory = await createTemporaryDirectory('thumbnail');
  let jxr: Awaited<ReturnType<typeof prepareJxr>> | undefined;
  try {
    const output = join(directory, 'preview.png');
    const limits = [
      '-limit',
      'thread',
      String(thumbnailThreads),
      '-limit',
      'memory',
      '128MiB',
      '-limit',
      'map',
      '256MiB',
      '-limit',
      'disk',
      // Large EXR files need a full-resolution pixel cache before resizing.
      // Keep this bounded independently for each of the limited preview workers.
      scratchDiskMiB === undefined
        ? extension === 'exr'
          ? '2GiB'
          : '256MiB'
        : `${scratchDiskMiB}MiB`,
      '-limit',
      'time',
      maxDimension > 192 ? '30' : '10'
    ];
    if (isJxr) jxr = await prepareJxr(file.path, jxrDecoder(decoder), signal, true);
    const color = isIff
      ? { hasIcc: false, depth: 8 }
      : jxr
        ? { hasIcc: jxr.info.hasIcc, depth: 32 }
        : await inspectPreviewColor(file, decoder, signal);
    let input = `${coder}:${file.path}[0]`;
    if (isIff) {
      const tool = iffTool(decoder);
      await inspectIff(file.path, tool, signal);
      input = join(directory, 'iff.png');
      await runTool(
        tool,
        [
          '--threads',
          String(thumbnailThreads),
          '--noautocc',
          '--no-autopremult',
          file.path,
          '--attrib:type=int',
          'oiio:UnassociatedAlpha',
          '1',
          '--fit',
          `${maxDimension}x${maxDimension}`,
          '-d',
          'uint8',
          '-o',
          input
        ],
        signal
      );
    }
    if (jxr) {
      input = jxr.path;
      if (jxr.info.linear) {
        const tools = previewTools(decoder);
        const encoded = join(directory, 'hdr.jxl');
        input = join(directory, 'sdr.png');
        await runTool(
          tools.encoder,
          [
            jxr.path,
            encoded,
            '--distance=0.01',
            '--effort=1',
            `--num_threads=${thumbnailThreads}`,
            ...jxr.args
          ],
          signal
        );
        await runTool(
          tools.decoder,
          [
            encoded,
            input,
            '--display_nits=203',
            '--color_space=RGB_D65_SRG_Rel_SRG',
            '--bits_per_sample=16',
            `--num_threads=${thumbnailThreads}`
          ],
          signal
        );
      }
    }
    const hdr = needsToneMapping(color);
    if (hdr)
      input = await toneMapPreview(input, color, directory, decoder, limits, signal, maxDimension);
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
        `${maxDimension}x${maxDimension}>`,
        '-strip',
        '-define',
        'png:include-chunk=sRGB',
        '-depth',
        '8',
        `PNG32:${output}`
      ],
      signal
    );
    if ((await stat(output)).size > maxBytes) throw new Error('Thumbnail exceeds size limit.');
    const data = await readFile(output);
    if (
      data.length < 24 ||
      !data.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))
    )
      throw new Error('Invalid thumbnail image.');
    const width = data.readUInt32BE(16);
    const height = data.readUInt32BE(20);
    if (!width || !height || width > maxDimension || height > maxDimension)
      throw new Error('Invalid thumbnail dimensions.');
    return { dataUrl: `data:image/png;base64,${data.toString('base64')}`, width, height };
  } finally {
    await jxr?.cleanup();
    if (
      dirname(resolve(directory)) !== resolve(tmpdir()) ||
      !basename(directory).startsWith('jxl-thumbnail-')
    )
      throw new Error('Invalid thumbnail temporary directory.');
    await rm(directory, { recursive: true, force: true });
  }
}
