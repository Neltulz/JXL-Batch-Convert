import { extname } from 'node:path';
import type { Settings } from '../../shared/types';
import { rasterCoders } from '../../shared/formats';
import { runTool } from './encoder';
import { inspectAncillaryMetadata } from './ancillary-metadata';
import { inspectSourceSrgb } from './source-color';
import { iffTool, inspectIff } from './iff';

export interface SourceContent {
  width: number;
  height: number;
  depth: number;
  frames: number;
  alpha: boolean;
  /** True only after a complete pixel scan establishes opacity. */
  alphaOpaque?: boolean;
  orientation: number;
  colorspace: string;
  profiles: string[];
  ancillaryMetadata?: 'none' | 'present' | 'unknown';
  sourceSrgb?: boolean;
}
export async function inspectSourceContent(
  path: string,
  executable: string | undefined,
  signal: AbortSignal
): Promise<SourceContent | undefined> {
  if (!executable) return undefined;
  const extension = extname(path).slice(1).toLowerCase();
  if (extension === 'iff') {
    const info = await inspectIff(path, iffTool(executable), signal);
    return {
      ...info,
      frames: 1,
      alpha: info.channels === 4,
      orientation: 1,
      colorspace: 'unknown',
      profiles: [],
      ancillaryMetadata: 'unknown'
    };
  }
  const coder = rasterCoders[extension];
  const inspected = await runTool(
    executable,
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
      '%w|%h|%z|%[channels]|%[colorspace]|%[orientation]|%n|%[profiles]\n',
      `${coder ? `${coder}:` : ''}${path}`
    ],
    signal
  );
  const frames = inspected.stdout
    .trim()
    .split(/\r?\n/)
    .map((line) => line.split('|'));
  // The raster pipeline converts the largest icon, which is not necessarily
  // the first entry in a multi-image ICO or CUR container.
  const first = ['ico', 'cur'].includes(extension)
    ? frames.reduce((largest, frame) =>
        Number(frame[0]) * Number(frame[1]) > Number(largest[0]) * Number(largest[1])
          ? frame
          : largest
      )
    : frames[0];
  const [width, height, depth] = first.map(Number);
  if (![width, height, depth].every((value) => Number.isInteger(value) && value > 0))
    return undefined;
  const orientation = [
    'Undefined',
    'TopLeft',
    'TopRight',
    'BottomRight',
    'BottomLeft',
    'LeftTop',
    'RightTop',
    'RightBottom',
    'LeftBottom'
  ].indexOf(first[5]);
  return {
    width,
    height,
    depth,
    frames: Math.max(frames.length, Number(first[6]) || 1),
    alpha: /a(?:\s|$)|alpha/i.test(first[3]),
    orientation: Math.max(1, orientation),
    colorspace: first[4],
    profiles: (first[7] ?? '').split(/[ ,]+/).filter(Boolean),
    ancillaryMetadata: await inspectAncillaryMetadata(path),
    sourceSrgb: await inspectSourceSrgb(path)
  };
}
export function protectionReasons(
  path: string,
  content: SourceContent | undefined,
  settings: Settings
): string[] {
  const reasons: string[] = [];
  const extension = extname(path).slice(1).toLowerCase();
  const defaults: Record<string, string> = {
    psd: 'Photoshop layers and document data are not preserved.',
    psb: 'Photoshop layers and document data are not preserved.',
    exr: 'EXR attributes, parts, channels, and floating-point content need preservation review.',
    iff: 'IFF metadata and color interpretation require preservation review.',
    tif: 'TIFF pages, tags, and extra channels need preservation review.',
    tiff: 'TIFF pages, tags, and extra channels need preservation review.',
    tga: 'TGA extension and developer data may be omitted.',
    icb: 'TGA extension and developer data may be omitted.',
    vda: 'TGA extension and developer data may be omitted.',
    vst: 'TGA extension and developer data may be omitted.',
    ico: 'Only the largest icon image is converted.',
    cur: 'Cursor images and hotspot data are not preserved.',
    jxr: 'JPEG XR attributes and reconstruction data need preservation review.',
    wdp: 'JPEG XR attributes and reconstruction data need preservation review.',
    hdp: 'JPEG XR attributes and reconstruction data need preservation review.'
  };
  if (defaults[extension]) reasons.push(defaults[extension]);
  if (!content) reasons.push('Content inspection was inconclusive.');
  else {
    if (content.ancillaryMetadata !== 'none')
      reasons.push(
        content.ancillaryMetadata === 'present'
          ? 'Source ancillary metadata may not be preserved.'
          : 'Source ancillary metadata could not be ruled out.'
      );
    if (content.frames > 1) reasons.push('The source contains multiple frames, pages, or layers.');
    if (content.profiles.length)
      reasons.push('Embedded profiles or metadata have not been compared byte for byte.');
    if (!/^(sRGB|RGB|Gray|LinearGray)$/i.test(content.colorspace))
      reasons.push(`Source color model ${content.colorspace || 'unknown'} may be transformed.`);
    if (settings.outputBitDepth !== 'auto' && settings.outputBitDepth < content.depth)
      reasons.push(
        `Output precision is reduced from ${content.depth} to ${settings.outputBitDepth} bits.`
      );
  }
  const advanced = settings as Settings & { keepInvisible?: boolean; alphaDistance?: number };
  const mayHaveAlpha =
    !/\.(?:jpe?g|jpe|jfif)$/i.test(path) &&
    content?.alpha !== false &&
    content?.alphaOpaque !== true;
  if (mayHaveAlpha && advanced.keepInvisible === false)
    reasons.push('RGB values under fully transparent pixels may be discarded.');
  if (mayHaveAlpha && (advanced.alphaDistance ?? 0) > 0)
    reasons.push('Alpha is encoded with a lossy distance.');
  return reasons;
}
