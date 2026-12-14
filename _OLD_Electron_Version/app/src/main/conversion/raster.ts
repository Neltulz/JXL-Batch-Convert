import { rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, extname, join, resolve } from 'node:path';
import { rasterCoders } from '../../shared/formats';
import { runTool } from './encoder';
import { readPngMetadata, type PngMetadata } from './png-metadata';
import { createTemporaryDirectory } from './temporary-directory';

export interface PreparedRaster {
  path: string;
  metadata: PngMetadata;
  description: string;
  cleanup(): Promise<void>;
}
export async function prepareRaster(
  input: string,
  executable: string,
  threads: number,
  signal: AbortSignal
): Promise<PreparedRaster> {
  const coder = rasterCoders[extname(input).slice(1).toLowerCase()];
  if (!coder) throw new Error('Unsupported raster input.');
  const directory = await createTemporaryDirectory('raster');
  const cleanup = async (): Promise<void> => {
    if (dirname(resolve(directory)) !== resolve(tmpdir()))
      throw new Error('Invalid image temporary directory.');
    await rm(directory, { recursive: true, force: true });
  };
  try {
    const limits = [
      '-limit',
      'thread',
      String(threads),
      '-limit',
      'memory',
      '512MiB',
      '-limit',
      'map',
      '1GiB'
    ];
    const source = `${coder}:${input}`;
    const identified = await runTool(
      executable,
      [
        'identify',
        '-quiet',
        ...limits,
        '-ping',
        '-format',
        '%w|%h|%z|%[colorspace]|%[profiles]|%[heic:cicp]\n',
        source
      ],
      signal
    );
    const frames = identified.stdout
      .trim()
      .split(/\r?\n/)
      .map((line) => line.split('|'));
    if (!frames.length || !frames[0][0]) throw new Error('Could not inspect this image.');
    const document = ['PSD', 'PSB'].includes(coder);
    const icon = ['ICO', 'CUR'].includes(coder);
    if (frames.length > 1 && !document && !icon)
      throw new Error(
        'Multi-page and animated inputs require separate images; no frames were discarded.'
      );
    const index = icon
      ? frames.reduce(
          (largest, frame, i) =>
            Number(frame[0]) * Number(frame[1]) >
            Number(frames[largest][0]) * Number(frames[largest][1])
              ? i
              : largest,
          0
        )
      : 0;
    const frame = frames[index];
    if (Number(frame[2]) > 16)
      throw new Error(
        'Floating-point/high-range images need a dedicated pipeline; refusing to reduce them to integer PNG.'
      );
    if (coder === 'HEIC' && !frame[4]?.toLowerCase().includes('icc')) {
      const [primaries, transfer] = (frame[5] ?? '').split('/').map(Number);
      if (primaries !== 1 || ![1, 6, 13].includes(transfer))
        throw new Error(
          'Unprofiled wide-gamut/HDR HEIC is not supported yet. Use the verified PQ/HLG AVIF path instead.'
        );
    }
    const output = join(directory, 'decoded.png');
    const color =
      frame[3] === 'CMYK'
        ? frame[4]?.includes('icc')
          ? ['-profile', join(dirname(executable), 'sRGB.icc')]
          : ['-colorspace', 'sRGB']
        : [];
    await runTool(
      executable,
      [
        ...limits,
        `${source}[${index}]`,
        '-auto-orient',
        ...color,
        '-depth',
        '16',
        `PNG64:${output}`
      ],
      signal
    );
    const metadata = await readPngMetadata(output);
    if (metadata.depth !== 16) throw new Error('Image decoder did not retain 16-bit precision.');
    return {
      path: output,
      metadata,
      description: `${coder}${document ? ' composite' : icon ? ' largest icon' : ''} → 16-bit RGBA.`,
      cleanup
    };
  } catch (error) {
    await cleanup();
    throw error;
  }
}
