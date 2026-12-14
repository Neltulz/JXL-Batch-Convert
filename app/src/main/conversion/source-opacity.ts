import { extname } from 'node:path';
import { rasterCoders } from '../../shared/formats';
import type { SourceContent } from './original-protection';
import { runTool } from './encoder';
import { iffTool, inspectIff } from './iff';
import { isPngFullyOpaque } from './png-opacity';

// Only formats decoded by the same ImageMagick path used by conversion.
const staticRaster = new Set([
  'webp',
  'tif',
  'tiff',
  'bmp',
  'dib',
  'psd',
  'psb',
  'tga',
  'icb',
  'vda',
  'vst',
  'dds',
  'pcx',
  'qoi',
  'sgi',
  'rgb',
  'rgba',
  'bw',
  'ras',
  'sun',
  'ff',
  'farbfeld'
]);
let previous: Promise<void> = Promise.resolve();

/** Fail closed unless a full, single-image decode establishes fully opaque alpha. */
export async function isSourceFullyOpaque(
  path: string | undefined,
  decoder: string | undefined,
  content: SourceContent | undefined,
  signal: AbortSignal
): Promise<boolean> {
  if (!path || !decoder || !content || content.frames !== 1 || !content.alpha || content.depth > 16)
    return false;
  const extension = extname(path).slice(1).toLowerCase();
  if (extension === 'png') return isPngFullyOpaque(path, decoder, signal);
  if (extension !== 'iff' && !staticRaster.has(extension)) return false;
  const wait = previous;
  let release!: () => void;
  previous = new Promise<void>((resolve) => {
    release = resolve;
  });
  try {
    await wait;
    signal.throwIfAborted();
    const timeout = AbortSignal.any([signal, AbortSignal.timeout(60000)]);
    if (extension === 'iff') {
      const tool = iffTool(decoder);
      const info = await inspectIff(path, tool, timeout);
      if (
        info.channels !== 4 ||
        info.width !== content.width ||
        info.height !== content.height ||
        info.depth !== content.depth
      )
        return false;
      const output = await runTool(
        tool,
        ['--noautocc', '--no-autopremult', '--info', '-v', '-a', '--stats', path],
        timeout,
        60000
      );
      const text = output.stdout;
      if (!/^\s*channel list:\s*R,\s*G,\s*B,\s*A\s*$/im.test(text)) return false;
      const minimum = text.match(
        /^\s*Stats Min:\s*(\d+)\s+(\d+)\s+(\d+)\s+(\d+)\s+\(of\s+(\d+)\)\s*$/im
      );
      const nan = text.match(/^\s*Stats NanCount:\s*(\d+)\s+(\d+)\s+(\d+)\s+(\d+)\s*$/im);
      const inf = text.match(/^\s*Stats InfCount:\s*(\d+)\s+(\d+)\s+(\d+)\s+(\d+)\s*$/im);
      return (
        !!minimum &&
        Number(minimum[4]) === 2 ** info.depth - 1 &&
        Number(minimum[5]) === 2 ** info.depth - 1 &&
        !!nan &&
        !!inf &&
        Number(nan[4]) === 0 &&
        Number(inf[4]) === 0
      );
    }
    const result = await runTool(
      decoder,
      [
        '-limit',
        'thread',
        '1',
        '-limit',
        'memory',
        '512MiB',
        '-limit',
        'map',
        '1GiB',
        '-limit',
        'disk',
        '2GiB',
        `${rasterCoders[extension]}:${path}[0]`,
        '-format',
        '%[opaque]',
        'info:'
      ],
      timeout,
      60000
    );
    return result.stdout.trim().toLowerCase() === 'true';
  } catch (error) {
    if (signal.aborted) throw error;
    return false;
  } finally {
    release();
  }
}
